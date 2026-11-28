//! Webhook-Relay: Events speichern und zuverlässig zustellen.
//!
//! Zustellung über eine Warteschlange in SQLite (`deliveries`). Ein Worker
//! beansprucht fällige Zeilen mit einer Lease (`locked_until`), sendet sie und
//! setzt sie auf `delivered`, `failed` (mit Backoff) oder `dead`. Stürzt der
//! Prozess während einer Zustellung ab, läuft die Lease aus und die Zeile wird
//! erneut versucht. Ziele müssen deshalb mit Wiederholungen rechnen; Matrix
//! bekommt eine stabile Transaktions-ID und dedupliziert selbst.

use std::time::{Duration, Instant};

use hmac::{Hmac, Mac};
use lettre::message::{Mailbox, header::ContentType};
use lettre::transport::smtp::authentication::Credentials;
use lettre::{AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::Sha256;

use crate::crypto::SecretBox;
use crate::db::{self, Db};

/// Größe der Antwort, die im Versuchsprotokoll landet.
const RESPONSE_EXCERPT: usize = 2048;
const LEASE_SECONDS: i64 = 120;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TargetKind {
    Teams,
    Mattermost,
    Matrix,
    Smtp,
    GenericWebhook,
}

impl TargetKind {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "teams" => Some(Self::Teams),
            "mattermost" => Some(Self::Mattermost),
            "matrix" => Some(Self::Matrix),
            "smtp" => Some(Self::Smtp),
            "generic_webhook" => Some(Self::GenericWebhook),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Teams => "teams",
            Self::Mattermost => "mattermost",
            Self::Matrix => "matrix",
            Self::Smtp => "smtp",
            Self::GenericWebhook => "generic_webhook",
        }
    }
}

/// Nicht geheime Einstellungen je Zielart (Spalte `config`).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WebhookConfig {
    pub url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MatrixConfig {
    pub homeserver: String,
    pub room_id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SmtpTls {
    None,
    Starttls,
    Tls,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SmtpConfig {
    pub host: String,
    pub port: u16,
    pub tls: SmtpTls,
    pub from: String,
    pub to: Vec<String>,
    #[serde(default)]
    pub username: Option<String>,
}

/// Prüft die Konfiguration eines Ziels. Liefert eine Fehlermeldung für die UI.
pub fn validate_target_config(
    kind: TargetKind,
    config: &Value,
    has_secret: bool,
) -> Result<(), String> {
    fn http_url(u: &str) -> Result<(), String> {
        let parsed = reqwest::Url::parse(u).map_err(|e| format!("Ungültige URL: {e}"))?;
        if !matches!(parsed.scheme(), "http" | "https") {
            return Err("Die URL muss mit http:// oder https:// beginnen.".into());
        }
        Ok(())
    }
    match kind {
        TargetKind::Teams | TargetKind::Mattermost | TargetKind::GenericWebhook => {
            let c: WebhookConfig = serde_json::from_value(config.clone())
                .map_err(|e| format!("Konfiguration: {e}"))?;
            http_url(&c.url)
        }
        TargetKind::Matrix => {
            let c: MatrixConfig = serde_json::from_value(config.clone())
                .map_err(|e| format!("Konfiguration: {e}"))?;
            http_url(&c.homeserver)?;
            if !c.room_id.starts_with('!') || !c.room_id.contains(':') {
                return Err("Die Raum-ID hat die Form !abc:server.tld.".into());
            }
            if !has_secret {
                return Err("Matrix braucht ein Access-Token als Geheimnis.".into());
            }
            Ok(())
        }
        TargetKind::Smtp => {
            let c: SmtpConfig = serde_json::from_value(config.clone())
                .map_err(|e| format!("Konfiguration: {e}"))?;
            if c.host.trim().is_empty() {
                return Err("SMTP-Host fehlt.".into());
            }
            c.from
                .parse::<Mailbox>()
                .map_err(|e| format!("Absender ungültig: {e}"))?;
            if c.to.is_empty() {
                return Err("Mindestens ein Empfänger ist nötig.".into());
            }
            for t in &c.to {
                t.parse::<Mailbox>()
                    .map_err(|e| format!("Empfänger '{t}' ungültig: {e}"))?;
            }
            if c.username.is_some() && !has_secret {
                return Err("Mit Benutzername wird auch ein Passwort gebraucht.".into());
            }
            Ok(())
        }
    }
}

/// Legt ein Event an und für jedes Ziel eine Zustellung.
pub async fn enqueue_event(
    db: &Db,
    origin: &str,
    source_id: Option<i64>,
    event_type: &str,
    idempotency_key: Option<&str>,
    payload: &Value,
    targets: &[i64],
) -> Result<i64, sqlx::Error> {
    let mut tx = db.begin().await?;
    let event_id: i64 = sqlx::query_scalar(
        "INSERT INTO events (origin, source_id, event_type, idempotency_key, payload) VALUES (?, ?, ?, ?, ?) RETURNING id",
    )
    .bind(origin)
    .bind(source_id)
    .bind(event_type)
    .bind(idempotency_key)
    .bind(payload.to_string())
    .fetch_one(&mut *tx)
    .await?;
    for t in targets {
        sqlx::query("INSERT OR IGNORE INTO deliveries (event_id, target_id) VALUES (?, ?)")
            .bind(event_id)
            .bind(t)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(event_id)
}

/// Einfache Glob-Prüfung für Event-Typen: `*` steht für beliebig viele Zeichen.
pub fn glob_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let (mut star, mut mark) = (None::<usize>, 0usize);
    while ti < t.len() {
        if pi < p.len() && (p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            mark = ti;
            pi += 1;
        } else if let Some(s) = star {
            pi = s + 1;
            mark += 1;
            ti = mark;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

/// Backoff: 30 s · 2^n, höchstens 6 h, plus bis zu 20 % Jitter.
pub fn backoff(attempt: i64) -> Duration {
    let base = 30u64.saturating_mul(1u64 << attempt.clamp(0, 16) as u32);
    let capped = base.min(6 * 3600);
    let jitter = (rand::random::<u64>() % (capped / 5 + 1)).min(capped);
    Duration::from_secs(capped + jitter)
}

#[derive(Debug, sqlx::FromRow)]
struct Claimed {
    id: i64,
    event_id: i64,
    target_id: i64,
    attempt_count: i64,
    max_attempts: i64,
}

#[derive(Debug, sqlx::FromRow)]
struct TargetRow {
    name: String,
    kind: String,
    config: String,
    secret_ciphertext: Option<Vec<u8>>,
    secret_nonce: Option<Vec<u8>>,
    enabled: i64,
}

#[derive(Debug, sqlx::FromRow)]
struct EventRow {
    id: i64,
    origin: String,
    event_type: String,
    payload: String,
    received_at: String,
}

/// Ergebnis eines Zustellversuchs.
#[derive(Debug)]
pub struct AttemptResult {
    pub ok: bool,
    pub http_status: Option<u16>,
    pub error: Option<String>,
    pub response_excerpt: Option<String>,
    /// Dauerhafter Fehler (z. B. 4xx außer 408/429): nicht wiederholen.
    pub permanent: bool,
}

pub struct Deliverer {
    pub db: Db,
    pub http: reqwest::Client,
    pub secrets: SecretBox,
    pub public_url: String,
}

impl Deliverer {
    /// Holt fällige Zustellungen und arbeitet sie ab. Liefert die Anzahl.
    pub async fn run_once(&self, batch: i64) -> Result<usize, sqlx::Error> {
        let now = chrono::Utc::now();
        let lease = db::ts(now + chrono::Duration::seconds(LEASE_SECONDS));
        let now_s = db::ts(now);
        let claimed: Vec<Claimed> = sqlx::query_as(
            "UPDATE deliveries SET status = 'in_flight', locked_until = ?
             WHERE id IN (
                SELECT id FROM deliveries
                WHERE (status IN ('pending', 'failed') AND next_attempt_at <= ?)
                   OR (status = 'in_flight' AND locked_until < ?)
                ORDER BY next_attempt_at LIMIT ?)
             RETURNING id, event_id, target_id, attempt_count, max_attempts",
        )
        .bind(&lease)
        .bind(&now_s)
        .bind(&now_s)
        .bind(batch)
        .fetch_all(&self.db)
        .await?;

        let n = claimed.len();
        let mut set = tokio::task::JoinSet::new();
        for c in claimed {
            let me = DelivererRef {
                db: self.db.clone(),
                http: self.http.clone(),
                secrets: self.secrets.clone(),
                public_url: self.public_url.clone(),
            };
            set.spawn(async move {
                if let Err(e) = me.deliver(c).await {
                    tracing::error!(error = %e, "delivery bookkeeping failed");
                }
            });
        }
        while set.join_next().await.is_some() {}
        Ok(n)
    }
}

#[derive(Clone)]
struct DelivererRef {
    db: Db,
    http: reqwest::Client,
    secrets: SecretBox,
    public_url: String,
}

impl DelivererRef {
    async fn deliver(&self, c: Claimed) -> Result<(), sqlx::Error> {
        let target: Option<TargetRow> = sqlx::query_as(
            "SELECT name, kind, config, secret_ciphertext, secret_nonce, enabled FROM notification_targets WHERE id = ?",
        )
        .bind(c.target_id)
        .fetch_optional(&self.db)
        .await?;
        let event: Option<EventRow> = sqlx::query_as(
            "SELECT id, origin, event_type, payload, received_at FROM events WHERE id = ?",
        )
        .bind(c.event_id)
        .fetch_optional(&self.db)
        .await?;

        let started = Instant::now();
        let result = match (target, event) {
            (Some(t), Some(e)) if t.enabled != 0 => self.send(&t, &e, c.id).await,
            (Some(_), Some(_)) => AttemptResult {
                ok: false,
                http_status: None,
                error: Some("target is disabled".into()),
                response_excerpt: None,
                permanent: true,
            },
            _ => AttemptResult {
                ok: false,
                http_status: None,
                error: Some("target or event no longer exists".into()),
                response_excerpt: None,
                permanent: true,
            },
        };
        let duration_ms = started.elapsed().as_millis() as i64;
        let now = chrono::Utc::now();
        let attempts = c.attempt_count + 1;

        sqlx::query(
            "INSERT INTO delivery_attempts (delivery_id, attempted_at, duration_ms, http_status, error, response_excerpt)
             VALUES (?, ?, ?, ?, ?, ?)",
        )
        .bind(c.id)
        .bind(db::ts(now))
        .bind(duration_ms)
        .bind(result.http_status.map(i64::from))
        .bind(&result.error)
        .bind(&result.response_excerpt)
        .execute(&self.db)
        .await?;

        if result.ok {
            sqlx::query(
                "UPDATE deliveries SET status = 'delivered', attempt_count = ?, last_attempt_at = ?, delivered_at = ?,
                    last_http_status = ?, last_error = NULL, locked_until = NULL WHERE id = ?",
            )
            .bind(attempts)
            .bind(db::ts(now))
            .bind(db::ts(now))
            .bind(result.http_status.map(i64::from))
            .bind(c.id)
            .execute(&self.db)
            .await?;
        } else {
            let dead = result.permanent || attempts >= c.max_attempts;
            let next = now + chrono::Duration::from_std(backoff(attempts - 1)).unwrap_or_default();
            sqlx::query(
                "UPDATE deliveries SET status = ?, attempt_count = ?, last_attempt_at = ?, next_attempt_at = ?,
                    last_http_status = ?, last_error = ?, locked_until = NULL WHERE id = ?",
            )
            .bind(if dead { "dead" } else { "failed" })
            .bind(attempts)
            .bind(db::ts(now))
            .bind(db::ts(next))
            .bind(result.http_status.map(i64::from))
            .bind(&result.error)
            .bind(c.id)
            .execute(&self.db)
            .await?;
            tracing::warn!(delivery = c.id, attempts, dead, error = ?result.error, "delivery failed");
        }
        Ok(())
    }

    async fn send(&self, t: &TargetRow, e: &EventRow, delivery_id: i64) -> AttemptResult {
        let secret = match (&t.secret_ciphertext, &t.secret_nonce) {
            (Some(ct), Some(n)) => match self.secrets.open(ct, n) {
                Ok(s) => Some(s),
                Err(err) => return failure(None, format!("secret: {err}"), true),
            },
            _ => None,
        };
        let config: Value = serde_json::from_str(&t.config).unwrap_or(json!({}));
        let msg = Rendered::from_event(e, &self.public_url);
        let Some(kind) = TargetKind::parse(&t.kind) else {
            return failure(None, format!("unknown target kind '{}'", t.kind), true);
        };
        tracing::debug!(target = %t.name, kind = kind.as_str(), event = e.id, "delivering");
        match kind {
            TargetKind::Mattermost => {
                let Ok(c) = serde_json::from_value::<WebhookConfig>(config) else {
                    return failure(None, "invalid config".into(), true);
                };
                let body = json!({ "username": "OpsPulse", "text": msg.markdown() });
                self.post_json(&c.url, &body, &[]).await
            }
            TargetKind::Teams => {
                let Ok(c) = serde_json::from_value::<WebhookConfig>(config) else {
                    return failure(None, "invalid config".into(), true);
                };
                self.post_json(&c.url, &msg.teams_card(), &[]).await
            }
            TargetKind::GenericWebhook => {
                let Ok(c) = serde_json::from_value::<WebhookConfig>(config) else {
                    return failure(None, "invalid config".into(), true);
                };
                let body = json!({
                    "id": e.id,
                    "origin": e.origin,
                    "type": e.event_type,
                    "received_at": e.received_at,
                    "payload": serde_json::from_str::<Value>(&e.payload).unwrap_or(Value::Null),
                });
                let raw = body.to_string();
                let mut headers = vec![("x-opspulse-event".to_string(), e.event_type.clone())];
                if let Some(s) = &secret {
                    headers.push(("x-opspulse-signature".into(), sign(s, raw.as_bytes())));
                }
                self.post_raw(&c.url, raw, &headers).await
            }
            TargetKind::Matrix => {
                let Ok(c) = serde_json::from_value::<MatrixConfig>(config) else {
                    return failure(None, "invalid config".into(), true);
                };
                let Some(token) = secret else {
                    return failure(None, "matrix access token missing".into(), true);
                };
                let url = format!(
                    "{}/_matrix/client/v3/rooms/{}/send/m.room.message/opspulse-{}",
                    c.homeserver.trim_end_matches('/'),
                    urlencoding::encode(&c.room_id),
                    delivery_id
                );
                let body = json!({
                    "msgtype": "m.text",
                    "body": msg.plain(),
                    "format": "org.matrix.custom.html",
                    "formatted_body": msg.html(),
                });
                let req = self.http.put(url).bearer_auth(token).json(&body);
                self.execute(req).await
            }
            TargetKind::Smtp => {
                let Ok(c) = serde_json::from_value::<SmtpConfig>(config) else {
                    return failure(None, "invalid config".into(), true);
                };
                send_mail(&c, secret.as_deref(), &msg).await
            }
        }
    }

    async fn post_json(
        &self,
        url: &str,
        body: &Value,
        headers: &[(String, String)],
    ) -> AttemptResult {
        self.post_raw(url, body.to_string(), headers).await
    }

    async fn post_raw(
        &self,
        url: &str,
        body: String,
        headers: &[(String, String)],
    ) -> AttemptResult {
        let mut req = self
            .http
            .post(url)
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(body);
        for (k, v) in headers {
            req = req.header(k.as_str(), v.as_str());
        }
        self.execute(req).await
    }

    async fn execute(&self, req: reqwest::RequestBuilder) -> AttemptResult {
        match req.timeout(Duration::from_secs(20)).send().await {
            Ok(resp) => {
                let status = resp.status();
                let text = resp.text().await.unwrap_or_default();
                let excerpt: String = text.chars().take(RESPONSE_EXCERPT).collect();
                if status.is_success() {
                    AttemptResult {
                        ok: true,
                        http_status: Some(status.as_u16()),
                        error: None,
                        response_excerpt: Some(excerpt),
                        permanent: false,
                    }
                } else {
                    let permanent = status.is_client_error()
                        && status != reqwest::StatusCode::REQUEST_TIMEOUT
                        && status != reqwest::StatusCode::TOO_MANY_REQUESTS;
                    AttemptResult {
                        ok: false,
                        http_status: Some(status.as_u16()),
                        error: Some(format!("HTTP {status}")),
                        response_excerpt: Some(excerpt),
                        permanent,
                    }
                }
            }
            Err(e) => failure(None, e.to_string(), false),
        }
    }
}

fn failure(status: Option<u16>, error: String, permanent: bool) -> AttemptResult {
    AttemptResult {
        ok: false,
        http_status: status,
        error: Some(error),
        response_excerpt: None,
        permanent,
    }
}

/// `sha256=<hex>` über den Body, HMAC mit dem Geheimnis des Ziels.
pub fn sign(secret: &str, body: &[u8]) -> String {
    let mut mac = <Hmac<Sha256> as Mac>::new_from_slice(secret.as_bytes()).unwrap_or_else(|_| {
        <Hmac<Sha256> as Mac>::new_from_slice(b"\0").expect("hmac accepts any key")
    });
    mac.update(body);
    format!("sha256={}", hex::encode(mac.finalize().into_bytes()))
}

async fn send_mail(c: &SmtpConfig, password: Option<&str>, msg: &Rendered) -> AttemptResult {
    let build = || -> Result<Message, String> {
        let mut b = Message::builder()
            .from(c.from.parse::<Mailbox>().map_err(|e| e.to_string())?)
            .subject(msg.subject());
        for t in &c.to {
            b = b.to(t.parse::<Mailbox>().map_err(|e| e.to_string())?);
        }
        b.header(ContentType::TEXT_PLAIN)
            .body(msg.plain())
            .map_err(|e| e.to_string())
    };
    let email = match build() {
        Ok(m) => m,
        Err(e) => return failure(None, format!("message: {e}"), true),
    };
    let builder = match c.tls {
        SmtpTls::Tls => AsyncSmtpTransport::<Tokio1Executor>::relay(&c.host),
        SmtpTls::Starttls => AsyncSmtpTransport::<Tokio1Executor>::starttls_relay(&c.host),
        SmtpTls::None => Ok(AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(
            &c.host,
        )),
    };
    let mut builder = match builder {
        Ok(b) => b.port(c.port).timeout(Some(Duration::from_secs(30))),
        Err(e) => return failure(None, format!("smtp: {e}"), true),
    };
    if let (Some(user), Some(pass)) = (&c.username, password) {
        builder = builder.credentials(Credentials::new(user.clone(), pass.to_string()));
    }
    match builder.build().send(email).await {
        Ok(resp) => AttemptResult {
            ok: true,
            http_status: None,
            error: None,
            response_excerpt: Some(resp.message().collect::<Vec<_>>().join(" ")),
            permanent: false,
        },
        Err(e) => failure(None, format!("smtp: {e}"), e.is_permanent()),
    }
}

/// Für Menschen aufbereiteter Inhalt eines Events.
struct Rendered {
    title: String,
    body: String,
    severity: Option<String>,
    facts: Vec<(String, String)>,
    link: Option<String>,
}

impl Rendered {
    fn from_event(e: &EventRow, public_url: &str) -> Self {
        let payload: Value = serde_json::from_str(&e.payload).unwrap_or(Value::Null);
        if e.origin == "alert" {
            let a = &payload["alert"];
            let state = a["state"].as_str().unwrap_or("");
            let prefix = match (e.event_type.as_str(), state) {
                ("alert.resolved", _) => "Behoben",
                ("alert.reminder", _) => "Erinnerung",
                _ => match a["severity"].as_str() {
                    Some("critical") => "Kritisch",
                    Some("warning") => "Warnung",
                    _ => "Hinweis",
                },
            };
            let link = (!public_url.is_empty())
                .then(|| format!("{}/alerts/{}", public_url.trim_end_matches('/'), a["id"]));
            return Self {
                title: format!("[{prefix}] {}", a["title"].as_str().unwrap_or("Alert")),
                body: a["message"].as_str().unwrap_or("").to_string(),
                severity: a["severity"].as_str().map(str::to_string),
                facts: vec![
                    (
                        "Quelle".into(),
                        a["source_type"].as_str().unwrap_or("").into(),
                    ),
                    (
                        "Seit".into(),
                        a["first_fired_at"].as_str().unwrap_or("").into(),
                    ),
                ],
                link,
            };
        }
        let title = payload["title"]
            .as_str()
            .map(str::to_string)
            .unwrap_or_else(|| e.event_type.clone());
        let body = payload["message"]
            .as_str()
            .map(str::to_string)
            .unwrap_or_else(|| {
                let pretty = serde_json::to_string_pretty(&payload).unwrap_or_default();
                pretty.chars().take(3000).collect()
            });
        Self {
            title,
            body,
            severity: payload["severity"].as_str().map(str::to_string),
            facts: vec![("Typ".into(), e.event_type.clone())],
            link: None,
        }
    }

    fn subject(&self) -> String {
        format!("OpsPulse: {}", self.title)
    }

    fn plain(&self) -> String {
        let mut s = format!("{}\n\n{}\n", self.title, self.body);
        for (k, v) in &self.facts {
            s.push_str(&format!("\n{k}: {v}"));
        }
        if let Some(l) = &self.link {
            s.push_str(&format!("\n\n{l}"));
        }
        s
    }

    fn markdown(&self) -> String {
        let mut s = format!("**{}**", self.title);
        if !self.body.is_empty() {
            s.push_str(&format!("\n{}", self.body));
        }
        for (k, v) in &self.facts {
            s.push_str(&format!("\n{k}: `{v}`"));
        }
        if let Some(l) = &self.link {
            s.push_str(&format!("\n[In OpsPulse öffnen]({l})"));
        }
        s
    }

    fn html(&self) -> String {
        let esc = |s: &str| {
            s.replace('&', "&amp;")
                .replace('<', "&lt;")
                .replace('>', "&gt;")
                .replace('"', "&quot;")
        };
        let mut s = format!("<strong>{}</strong>", esc(&self.title));
        if !self.body.is_empty() {
            s.push_str(&format!("<br>{}", esc(&self.body).replace('\n', "<br>")));
        }
        for (k, v) in &self.facts {
            s.push_str(&format!("<br>{}: <code>{}</code>", esc(k), esc(v)));
        }
        if let Some(l) = &self.link {
            s.push_str(&format!(
                "<br><a href=\"{}\">In OpsPulse öffnen</a>",
                esc(l)
            ));
        }
        s
    }

    /// Adaptive Card für Teams-Workflows (Incoming-Webhook-Nachfolger).
    fn teams_card(&self) -> Value {
        let color = match self.severity.as_deref() {
            Some("critical") => "Attention",
            Some("warning") => "Warning",
            _ => "Default",
        };
        let facts: Vec<Value> = self
            .facts
            .iter()
            .map(|(k, v)| json!({ "title": k, "value": v }))
            .collect();
        let mut body = vec![
            json!({ "type": "TextBlock", "text": self.title, "weight": "Bolder", "size": "Medium", "wrap": true, "color": color }),
        ];
        if !self.body.is_empty() {
            body.push(json!({ "type": "TextBlock", "text": self.body, "wrap": true }));
        }
        body.push(json!({ "type": "FactSet", "facts": facts }));
        let mut card = json!({
            "$schema": "http://adaptivecards.io/schemas/adaptive-card.json",
            "type": "AdaptiveCard",
            "version": "1.4",
            "body": body,
        });
        if let Some(l) = &self.link {
            card["actions"] =
                json!([{ "type": "Action.OpenUrl", "title": "In OpsPulse öffnen", "url": l }]);
        }
        json!({
            "type": "message",
            "attachments": [{ "contentType": "application/vnd.microsoft.card.adaptive", "content": card }]
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn globbing() {
        assert!(glob_match("*", "anything"));
        assert!(glob_match("backup.*", "backup.done"));
        assert!(!glob_match("backup.*", "deploy.done"));
        assert!(glob_match("*.failed", "backup.nightly.failed"));
        assert!(glob_match("a*b*c", "aXXbYYc"));
        assert!(!glob_match("a*b*c", "aXXbYY"));
        assert!(glob_match("exact", "exact"));
    }

    #[test]
    fn backoff_grows_and_caps() {
        assert!(backoff(0) >= Duration::from_secs(30));
        assert!(backoff(0) <= Duration::from_secs(36));
        assert!(backoff(30) <= Duration::from_secs(6 * 3600 + 6 * 3600 / 5));
        assert!(backoff(3) >= Duration::from_secs(240));
    }

    #[test]
    fn signature_is_stable() {
        assert_eq!(
            sign("key", b"The quick brown fox jumps over the lazy dog"),
            "sha256=f7bc83f430538424b13298e6aa6fb143ef4d59a14946175997479dbc2d1a3cd8"
        );
    }

    #[test]
    fn target_validation() {
        assert!(
            validate_target_config(
                TargetKind::Mattermost,
                &json!({"url": "https://mm/hooks/x"}),
                false
            )
            .is_ok()
        );
        assert!(
            validate_target_config(TargetKind::Mattermost, &json!({"url": "ftp://x"}), false)
                .is_err()
        );
        assert!(
            validate_target_config(
                TargetKind::Matrix,
                &json!({"homeserver": "https://m.org", "room_id": "!a:m.org"}),
                false
            )
            .is_err()
        );
        assert!(
            validate_target_config(
                TargetKind::Matrix,
                &json!({"homeserver": "https://m.org", "room_id": "!a:m.org"}),
                true
            )
            .is_ok()
        );
        assert!(validate_target_config(
            TargetKind::Smtp,
            &json!({"host": "mail", "port": 587, "tls": "starttls", "from": "ops@example.org", "to": ["a@example.org"]}),
            false
        )
        .is_ok());
    }

    #[tokio::test]
    async fn claim_and_fail_with_backoff() {
        let pool = db::test_pool().await;
        let target: i64 = sqlx::query_scalar(
            "INSERT INTO notification_targets (name, kind, config) VALUES ('hook', 'generic_webhook', '{\"url\":\"http://127.0.0.1:9/x\"}') RETURNING id",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        enqueue_event(
            &pool,
            "system",
            None,
            "test",
            None,
            &json!({"title": "t"}),
            &[target],
        )
        .await
        .unwrap();
        let d = Deliverer {
            db: pool.clone(),
            http: reqwest::Client::new(),
            secrets: SecretBox::new([1; 32]),
            public_url: String::new(),
        };
        assert_eq!(d.run_once(10).await.unwrap(), 1);
        let (status, attempts): (String, i64) =
            sqlx::query_as("SELECT status, attempt_count FROM deliveries")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(status, "failed");
        assert_eq!(attempts, 1);
        // Nicht sofort erneut fällig.
        assert_eq!(d.run_once(10).await.unwrap(), 0);
    }
}
