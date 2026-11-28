//! TLS-Radar: Endpunkte verwalten und Prüfverlauf.

use axum::Json;
use axum::extract::State;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::audit::Entry;
use crate::auth::{CurrentUser, Role};
use crate::db;
use crate::error::{ApiError, ApiJson, ApiPath, ApiResult};
use crate::state::AppState;

#[derive(Serialize, sqlx::FromRow)]
pub struct EndpointRow {
    id: i64,
    name: String,
    host: String,
    port: i64,
    sni: String,
    protocol: String,
    #[serde(serialize_with = "super::users::ser_bool")]
    verify_chain: i64,
    custom_ca_pem: Option<String>,
    warn_days: String,
    check_interval_seconds: i64,
    timeout_ms: i64,
    #[serde(serialize_with = "super::users::ser_bool")]
    enabled: i64,
    last_checked_at: Option<String>,
    next_check_at: Option<String>,
    last_status: String,
    last_not_after: Option<String>,
    last_error: Option<String>,
    notified_threshold_days: Option<i64>,
    created_at: String,
    updated_at: String,
}

fn to_json(r: &EndpointRow) -> Value {
    let mut v = serde_json::to_value(r).unwrap_or(json!({}));
    v["warn_days"] = serde_json::from_str(&r.warn_days).unwrap_or(json!([30, 14, 3]));
    v["has_custom_ca"] = json!(r.custom_ca_pem.is_some());
    v["days_left"] = json!(
        r.last_not_after
            .as_deref()
            .and_then(db::parse_ts)
            .map(|t| (t - chrono::Utc::now()).num_days())
    );
    v
}

pub async fn list(State(app): State<AppState>, _u: CurrentUser) -> ApiResult<Json<Value>> {
    let rows: Vec<EndpointRow> = sqlx::query_as(
        "SELECT * FROM tls_endpoints ORDER BY last_not_after IS NULL, last_not_after, name",
    )
    .fetch_all(&app.db)
    .await?;
    Ok(Json(Value::Array(rows.iter().map(to_json).collect())))
}

pub async fn detail(
    State(app): State<AppState>,
    _u: CurrentUser,
    ApiPath(id): ApiPath<i64>,
) -> ApiResult<Json<Value>> {
    let row: EndpointRow = sqlx::query_as("SELECT * FROM tls_endpoints WHERE id = ?")
        .bind(id)
        .fetch_optional(&app.db)
        .await?
        .ok_or(ApiError::NotFound)?;
    #[derive(Serialize, sqlx::FromRow)]
    struct Check {
        id: i64,
        checked_at: String,
        reachable: i64,
        chain_valid: Option<i64>,
        hostname_matches: Option<i64>,
        error: Option<String>,
        latency_ms: Option<i64>,
        tls_version: Option<String>,
        subject: Option<String>,
        issuer: Option<String>,
        san: Option<String>,
        serial_hex: Option<String>,
        fingerprint_sha256: Option<String>,
        not_before: Option<String>,
        not_after: Option<String>,
    }
    let checks: Vec<Check> = sqlx::query_as(
        "SELECT id, checked_at, reachable, chain_valid, hostname_matches, error, latency_ms, tls_version, subject,
                issuer, san, serial_hex, fingerprint_sha256, not_before, not_after
         FROM tls_checks WHERE endpoint_id = ? ORDER BY id DESC LIMIT 50",
    )
    .bind(id)
    .fetch_all(&app.db)
    .await?;
    let checks: Vec<Value> = checks
        .into_iter()
        .map(|c| {
            let mut v = serde_json::to_value(&c).unwrap_or(json!({}));
            v["reachable"] = json!(c.reachable != 0);
            v["chain_valid"] = json!(c.chain_valid.map(|x| x != 0));
            v["hostname_matches"] = json!(c.hostname_matches.map(|x| x != 0));
            v["san"] = c
                .san
                .as_deref()
                .and_then(|s| serde_json::from_str(s).ok())
                .unwrap_or(json!([]));
            v
        })
        .collect();
    let mut v = to_json(&row);
    v["checks"] = Value::Array(checks);
    Ok(Json(v))
}

#[derive(Deserialize)]
pub struct EndpointInput {
    name: String,
    host: String,
    port: u16,
    #[serde(default)]
    sni: String,
    #[serde(default = "tls")]
    protocol: String,
    #[serde(default = "yes")]
    verify_chain: bool,
    custom_ca_pem: Option<String>,
    #[serde(default = "warn")]
    warn_days: Vec<i64>,
    #[serde(default = "interval")]
    check_interval_seconds: i64,
    #[serde(default = "timeout")]
    timeout_ms: i64,
    #[serde(default = "yes")]
    enabled: bool,
}

fn tls() -> String {
    "tls".into()
}
fn yes() -> bool {
    true
}
fn warn() -> Vec<i64> {
    vec![30, 14, 3]
}
fn interval() -> i64 {
    21600
}
fn timeout() -> i64 {
    10000
}

impl EndpointInput {
    fn check(&mut self) -> ApiResult<()> {
        self.name = self.name.trim().to_string();
        self.host = self.host.trim().to_ascii_lowercase();
        self.sni = self.sni.trim().to_ascii_lowercase();
        if self.name.is_empty() || self.name.len() > 200 {
            return Err(ApiError::validation("Der Name braucht 1 bis 200 Zeichen."));
        }
        let host_ok = |h: &str| {
            !h.is_empty()
                && h.len() <= 253
                && h.chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':'))
        };
        if !host_ok(&self.host) || (!self.sni.is_empty() && !host_ok(&self.sni)) {
            return Err(ApiError::validation(
                "Host bzw. SNI enthält unzulässige Zeichen.",
            ));
        }
        if self.port == 0 {
            return Err(ApiError::validation("Der Port liegt zwischen 1 und 65535."));
        }
        if crate::tls_check::Protocol::parse(&self.protocol).is_none() {
            return Err(ApiError::validation("Unbekanntes Protokoll."));
        }
        self.warn_days.sort_unstable_by(|a, b| b.cmp(a));
        self.warn_days.dedup();
        if self.warn_days.is_empty()
            || self.warn_days.len() > 5
            || self.warn_days.iter().any(|d| !(1..=365).contains(d))
        {
            return Err(ApiError::validation(
                "1 bis 5 Warnstufen zwischen 1 und 365 Tagen.",
            ));
        }
        if !(300..=604_800).contains(&self.check_interval_seconds) {
            return Err(ApiError::validation(
                "Das Prüfintervall liegt zwischen 5 Minuten und 7 Tagen.",
            ));
        }
        if !(500..=60_000).contains(&self.timeout_ms) {
            return Err(ApiError::validation(
                "Das Zeitlimit liegt zwischen 0,5 und 60 Sekunden.",
            ));
        }
        if let Some(pem) = &self.custom_ca_pem {
            if pem.trim().is_empty() {
                self.custom_ca_pem = None;
            } else if !pem.contains("-----BEGIN CERTIFICATE-----") || pem.len() > 64 * 1024 {
                return Err(ApiError::validation(
                    "Die eigene CA muss als PEM-Zertifikat vorliegen.",
                ));
            }
        }
        Ok(())
    }
}

fn conflict(e: sqlx::Error) -> ApiError {
    match &e {
        sqlx::Error::Database(d) if d.is_unique_violation() => {
            ApiError::Conflict("Dieser Endpunkt wird schon überwacht.".into())
        }
        _ => e.into(),
    }
}

pub async fn create(
    State(app): State<AppState>,
    user: CurrentUser,
    ApiJson(mut input): ApiJson<EndpointInput>,
) -> ApiResult<Json<Value>> {
    user.require(Role::Operator)?;
    input.check()?;
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO tls_endpoints (name, host, port, sni, protocol, verify_chain, custom_ca_pem, warn_days,
            check_interval_seconds, timeout_ms, enabled, next_check_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?) RETURNING id",
    )
    .bind(&input.name)
    .bind(&input.host)
    .bind(i64::from(input.port))
    .bind(&input.sni)
    .bind(&input.protocol)
    .bind(input.verify_chain)
    .bind(&input.custom_ca_pem)
    .bind(json!(input.warn_days).to_string())
    .bind(input.check_interval_seconds)
    .bind(input.timeout_ms)
    .bind(input.enabled)
    .bind(db::now())
    .fetch_one(&app.db)
    .await
    .map_err(conflict)?;
    app.audit
        .record(
            &user.actor(),
            Entry::new("tls.create")
                .target("tls_endpoint", id)
                .meta(json!({ "host": input.host, "port": input.port })),
        )
        .await?;
    // Sofort prüfen, damit die Oberfläche gleich ein Ergebnis zeigt.
    crate::tls_check::check_endpoint(&app, id).await?;
    detail(State(app), user, ApiPath(id)).await
}

pub async fn update(
    State(app): State<AppState>,
    user: CurrentUser,
    ApiPath(id): ApiPath<i64>,
    ApiJson(mut input): ApiJson<EndpointInput>,
) -> ApiResult<Json<Value>> {
    user.require(Role::Operator)?;
    input.check()?;
    let n = sqlx::query(
        "UPDATE tls_endpoints SET name = ?, host = ?, port = ?, sni = ?, protocol = ?, verify_chain = ?, custom_ca_pem = ?,
            warn_days = ?, check_interval_seconds = ?, timeout_ms = ?, enabled = ?, updated_at = ?, next_check_at = ?,
            notified_threshold_days = NULL WHERE id = ?",
    )
    .bind(&input.name)
    .bind(&input.host)
    .bind(i64::from(input.port))
    .bind(&input.sni)
    .bind(&input.protocol)
    .bind(input.verify_chain)
    .bind(&input.custom_ca_pem)
    .bind(json!(input.warn_days).to_string())
    .bind(input.check_interval_seconds)
    .bind(input.timeout_ms)
    .bind(input.enabled)
    .bind(db::now())
    .bind(db::now())
    .bind(id)
    .execute(&app.db)
    .await
    .map_err(conflict)?
    .rows_affected();
    if n == 0 {
        return Err(ApiError::NotFound);
    }
    if !input.enabled {
        app.alerts
            .resolve_prefix_except(&format!("tls:{id}:"), &[])
            .await?;
    }
    app.audit
        .record(
            &user.actor(),
            Entry::new("tls.update").target("tls_endpoint", id),
        )
        .await?;
    detail(State(app), user, ApiPath(id)).await
}

pub async fn remove(
    State(app): State<AppState>,
    user: CurrentUser,
    ApiPath(id): ApiPath<i64>,
) -> ApiResult<Json<Value>> {
    user.require(Role::Operator)?;
    let n = sqlx::query("DELETE FROM tls_endpoints WHERE id = ?")
        .bind(id)
        .execute(&app.db)
        .await?
        .rows_affected();
    if n == 0 {
        return Err(ApiError::NotFound);
    }
    app.alerts
        .resolve_prefix_except(&format!("tls:{id}:"), &[])
        .await?;
    app.audit
        .record(
            &user.actor(),
            Entry::new("tls.delete").target("tls_endpoint", id),
        )
        .await?;
    Ok(Json(json!({ "ok": true })))
}

pub async fn check_now(
    State(app): State<AppState>,
    user: CurrentUser,
    ApiPath(id): ApiPath<i64>,
) -> ApiResult<Json<Value>> {
    user.require(Role::Operator)?;
    let r = crate::tls_check::check_endpoint(&app, id)
        .await?
        .ok_or(ApiError::NotFound)?;
    Ok(Json(
        serde_json::to_value(r).map_err(|e| ApiError::Internal(e.into()))?,
    ))
}
