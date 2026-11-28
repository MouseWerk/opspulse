//! Heartbeats (Dead-Man's-Switch): Verwaltung und öffentliche Ping-Endpunkte.

use axum::Json;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::alerts::{AlertSpec, Severity};
use crate::audit::Entry;
use crate::auth::{ClientIp, CurrentUser, Role};
use crate::db;
use crate::error::{ApiError, ApiJson, ApiPath, ApiQuery, ApiResult};
use crate::state::{AppState, LiveEvent};

use super::{Page, base_url};

const MAX_PAYLOAD: usize = 64 * 1024;

#[derive(Serialize, sqlx::FromRow)]
pub struct HeartbeatRow {
    id: i64,
    uuid: String,
    name: String,
    description: String,
    interval_seconds: i64,
    grace_seconds: i64,
    max_runtime_seconds: Option<i64>,
    status: String,
    last_ping_at: Option<String>,
    last_success_at: Option<String>,
    last_start_at: Option<String>,
    last_exit_code: Option<i64>,
    next_due_at: Option<String>,
    tags: String,
    created_at: String,
    updated_at: String,
}

fn with_urls(row: &HeartbeatRow, base: &str) -> Value {
    let mut v = serde_json::to_value(row).unwrap_or(json!({}));
    v["tags"] = serde_json::from_str(&row.tags).unwrap_or(json!([]));
    let ping = format!("{base}/api/v1/ping/{}", row.uuid);
    v["ping_url"] = json!(ping);
    v["examples"] = json!({
        "curl": format!("curl -fsS -m 10 --retry 3 -o /dev/null {ping}"),
        "cron": format!("0 3 * * * /usr/local/bin/backup.sh && curl -fsS -m 10 --retry 3 -o /dev/null {ping} || curl -fsS -m 10 --retry 3 -o /dev/null {ping}/fail"),
        "systemd": format!("ExecStartPost=/usr/bin/curl -fsS -m 10 --retry 3 -o /dev/null {ping}"),
        "exit_code": format!("/usr/local/bin/job.sh; curl -fsS -m 10 --retry 3 --data-binary @/tmp/job.log {ping}/$?"),
    });
    v
}

pub async fn list(
    State(app): State<AppState>,
    _u: CurrentUser,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    let rows: Vec<HeartbeatRow> = sqlx::query_as("SELECT * FROM heartbeats ORDER BY name")
        .fetch_all(&app.db)
        .await?;
    let base = base_url(&app, &headers);
    Ok(Json(Value::Array(
        rows.iter().map(|r| with_urls(r, &base)).collect(),
    )))
}

pub async fn detail(
    State(app): State<AppState>,
    _u: CurrentUser,
    headers: HeaderMap,
    ApiPath(id): ApiPath<i64>,
) -> ApiResult<Json<Value>> {
    let row: HeartbeatRow = sqlx::query_as("SELECT * FROM heartbeats WHERE id = ?")
        .bind(id)
        .fetch_optional(&app.db)
        .await?
        .ok_or(ApiError::NotFound)?;
    Ok(Json(with_urls(&row, &base_url(&app, &headers))))
}

#[derive(Deserialize)]
pub struct HeartbeatInput {
    name: String,
    #[serde(default)]
    description: String,
    interval_seconds: i64,
    #[serde(default = "default_grace")]
    grace_seconds: i64,
    max_runtime_seconds: Option<i64>,
    #[serde(default)]
    tags: Vec<String>,
}

fn default_grace() -> i64 {
    300
}

impl HeartbeatInput {
    fn check(&self) -> ApiResult<()> {
        let name = self.name.trim();
        if name.is_empty() || name.len() > 200 {
            return Err(ApiError::validation("Der Name braucht 1 bis 200 Zeichen."));
        }
        if !(60..=31_536_000).contains(&self.interval_seconds) {
            return Err(ApiError::validation(
                "Das Intervall liegt zwischen 1 Minute und 1 Jahr.",
            ));
        }
        if !(0..=604_800).contains(&self.grace_seconds) {
            return Err(ApiError::validation(
                "Die Grace-Zeit liegt zwischen 0 und 7 Tagen.",
            ));
        }
        if self.max_runtime_seconds.is_some_and(|m| m <= 0) {
            return Err(ApiError::validation(
                "Die Höchstlaufzeit muss positiv sein.",
            ));
        }
        if self.tags.len() > 20 || self.tags.iter().any(|t| t.is_empty() || t.len() > 40) {
            return Err(ApiError::validation(
                "Höchstens 20 Tags mit je 1 bis 40 Zeichen.",
            ));
        }
        Ok(())
    }
}

pub async fn create(
    State(app): State<AppState>,
    user: CurrentUser,
    headers: HeaderMap,
    ApiJson(input): ApiJson<HeartbeatInput>,
) -> ApiResult<Json<Value>> {
    user.require(Role::Operator)?;
    input.check()?;
    let uuid = uuid::Uuid::new_v4().to_string();
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO heartbeats (uuid, name, description, interval_seconds, grace_seconds, max_runtime_seconds,
            tags, created_by_user_id) VALUES (?, ?, ?, ?, ?, ?, ?, ?) RETURNING id",
    )
    .bind(&uuid)
    .bind(input.name.trim())
    .bind(input.description.trim())
    .bind(input.interval_seconds)
    .bind(input.grace_seconds)
    .bind(input.max_runtime_seconds)
    .bind(json!(input.tags).to_string())
    .bind(user.id)
    .fetch_one(&app.db)
    .await?;
    app.audit
        .record(
            &user.actor(),
            Entry::new("heartbeat.create")
                .target("heartbeat", id)
                .meta(json!({ "name": input.name.trim() })),
        )
        .await?;
    detail(State(app), user, headers, ApiPath(id)).await
}

pub async fn update(
    State(app): State<AppState>,
    user: CurrentUser,
    headers: HeaderMap,
    ApiPath(id): ApiPath<i64>,
    ApiJson(input): ApiJson<HeartbeatInput>,
) -> ApiResult<Json<Value>> {
    user.require(Role::Operator)?;
    input.check()?;
    // Neues Intervall wirkt sofort auf die nächste Fälligkeit.
    let n = sqlx::query(
        "UPDATE heartbeats SET name = ?, description = ?, interval_seconds = ?, grace_seconds = ?,
            max_runtime_seconds = ?, tags = ?, updated_at = ?,
            next_due_at = CASE WHEN last_success_at IS NULL THEN next_due_at
                ELSE strftime('%Y-%m-%dT%H:%M:%fZ', last_success_at, '+' || ? || ' seconds') END
         WHERE id = ?",
    )
    .bind(input.name.trim())
    .bind(input.description.trim())
    .bind(input.interval_seconds)
    .bind(input.grace_seconds)
    .bind(input.max_runtime_seconds)
    .bind(json!(input.tags).to_string())
    .bind(db::now())
    .bind(input.interval_seconds)
    .bind(id)
    .execute(&app.db)
    .await?
    .rows_affected();
    if n == 0 {
        return Err(ApiError::NotFound);
    }
    app.audit
        .record(
            &user.actor(),
            Entry::new("heartbeat.update").target("heartbeat", id),
        )
        .await?;
    detail(State(app), user, headers, ApiPath(id)).await
}

pub async fn remove(
    State(app): State<AppState>,
    user: CurrentUser,
    ApiPath(id): ApiPath<i64>,
) -> ApiResult<Json<Value>> {
    user.require(Role::Operator)?;
    let name: Option<String> = sqlx::query_scalar("SELECT name FROM heartbeats WHERE id = ?")
        .bind(id)
        .fetch_optional(&app.db)
        .await?;
    let name = name.ok_or(ApiError::NotFound)?;
    sqlx::query("DELETE FROM heartbeats WHERE id = ?")
        .bind(id)
        .execute(&app.db)
        .await?;
    app.alerts
        .resolve_prefix_except(&format!("heartbeat:{id}:"), &[])
        .await?;
    app.audit
        .record(
            &user.actor(),
            Entry::new("heartbeat.delete")
                .target("heartbeat", id)
                .meta(json!({ "name": name })),
        )
        .await?;
    Ok(Json(json!({ "ok": true })))
}

pub async fn pause(
    State(app): State<AppState>,
    user: CurrentUser,
    ApiPath(id): ApiPath<i64>,
) -> ApiResult<Json<Value>> {
    user.require(Role::Operator)?;
    let n = sqlx::query("UPDATE heartbeats SET status = 'paused', updated_at = ? WHERE id = ?")
        .bind(db::now())
        .bind(id)
        .execute(&app.db)
        .await?
        .rows_affected();
    if n == 0 {
        return Err(ApiError::NotFound);
    }
    app.alerts
        .resolve_prefix_except(&format!("heartbeat:{id}:"), &[])
        .await?;
    app.audit
        .record(
            &user.actor(),
            Entry::new("heartbeat.pause").target("heartbeat", id),
        )
        .await?;
    Ok(Json(json!({ "ok": true })))
}

pub async fn resume(
    State(app): State<AppState>,
    user: CurrentUser,
    ApiPath(id): ApiPath<i64>,
) -> ApiResult<Json<Value>> {
    user.require(Role::Operator)?;
    // Nach dem Fortsetzen wird erst der nächste Ping wieder erwartet.
    let n = sqlx::query(
        "UPDATE heartbeats SET status = 'new', next_due_at = NULL, updated_at = ? WHERE id = ? AND status = 'paused'",
    )
    .bind(db::now())
    .bind(id)
    .execute(&app.db)
    .await?
    .rows_affected();
    if n == 0 {
        return Err(ApiError::Conflict(
            "Der Heartbeat ist nicht pausiert.".into(),
        ));
    }
    app.audit
        .record(
            &user.actor(),
            Entry::new("heartbeat.resume").target("heartbeat", id),
        )
        .await?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Serialize, sqlx::FromRow)]
pub struct PingRow {
    id: i64,
    received_at: String,
    kind: String,
    exit_code: Option<i64>,
    duration_ms: Option<i64>,
    payload: Option<String>,
    #[serde(serialize_with = "super::users::ser_bool")]
    payload_truncated: i64,
    source_ip: Option<String>,
    user_agent: Option<String>,
}

pub async fn pings(
    State(app): State<AppState>,
    _u: CurrentUser,
    ApiPath(id): ApiPath<i64>,
    ApiQuery(p): ApiQuery<Page>,
) -> ApiResult<Json<Vec<PingRow>>> {
    Ok(Json(
        sqlx::query_as(
            "SELECT id, received_at, kind, exit_code, duration_ms, payload, payload_truncated, source_ip, user_agent
             FROM heartbeat_pings WHERE heartbeat_id = ? AND id < ? ORDER BY id DESC LIMIT ?",
        )
        .bind(id)
        .bind(p.before())
        .bind(p.limit(100, 1000))
        .fetch_all(&app.db)
        .await?,
    ))
}

// --- Öffentliche Ping-Endpunkte --------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PingKind {
    Success,
    Fail,
    Start,
    Log,
}

pub async fn ping_success(
    State(app): State<AppState>,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    ApiPath(uuid): ApiPath<String>,
    body: Bytes,
) -> impl IntoResponse {
    record_ping(&app, &uuid, PingKind::Success, None, ip, &headers, &body).await
}

pub async fn ping_kind(
    State(app): State<AppState>,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    ApiPath((uuid, kind)): ApiPath<(String, String)>,
    body: Bytes,
) -> impl IntoResponse {
    let (kind, code) = match kind.as_str() {
        "start" => (PingKind::Start, None),
        "fail" => (PingKind::Fail, None),
        "log" => (PingKind::Log, None),
        n => match n.parse::<i64>() {
            Ok(c) if (0..=255).contains(&c) => (
                if c == 0 {
                    PingKind::Success
                } else {
                    PingKind::Fail
                },
                Some(c),
            ),
            _ => return (StatusCode::BAD_REQUEST, "unknown ping type\n").into_response(),
        },
    };
    record_ping(&app, &uuid, kind, code, ip, &headers, &body)
        .await
        .into_response()
}

#[derive(sqlx::FromRow)]
struct PingTarget {
    id: i64,
    name: String,
    status: String,
    interval_seconds: i64,
    last_start_at: Option<String>,
}

async fn record_ping(
    app: &AppState,
    uuid: &str,
    kind: PingKind,
    exit_code: Option<i64>,
    ip: Option<String>,
    headers: &HeaderMap,
    body: &[u8],
) -> axum::response::Response {
    // Kurze Antworten ohne Details: der Endpunkt ist öffentlich.
    if uuid::Uuid::parse_str(uuid).is_err() {
        return (StatusCode::NOT_FOUND, "not found\n").into_response();
    }
    let key = format!("ping:{uuid}");
    if !app
        .limiter
        .check(&key, 60, std::time::Duration::from_secs(60))
    {
        return (StatusCode::TOO_MANY_REQUESTS, "rate limited\n").into_response();
    }
    match handle_ping(app, uuid, kind, exit_code, ip, headers, body).await {
        Ok(true) => (StatusCode::OK, "OK\n").into_response(),
        Ok(false) => (StatusCode::NOT_FOUND, "not found\n").into_response(),
        Err(e) => {
            tracing::error!(error = %e, "ping failed");
            (StatusCode::INTERNAL_SERVER_ERROR, "error\n").into_response()
        }
    }
}

async fn handle_ping(
    app: &AppState,
    uuid: &str,
    kind: PingKind,
    exit_code: Option<i64>,
    ip: Option<String>,
    headers: &HeaderMap,
    body: &[u8],
) -> Result<bool, sqlx::Error> {
    let hb: Option<PingTarget> = sqlx::query_as(
        "SELECT id, name, status, interval_seconds, last_start_at FROM heartbeats WHERE uuid = ?",
    )
    .bind(uuid.to_ascii_lowercase())
    .fetch_optional(&app.db)
    .await?;
    let Some(hb) = hb else {
        return Ok(false);
    };
    let now = chrono::Utc::now();
    let now_s = db::ts(now);
    let truncated = body.len() > MAX_PAYLOAD;
    let payload = (!body.is_empty()).then(|| {
        let slice = &body[..body.len().min(MAX_PAYLOAD)];
        let mut s = String::from_utf8_lossy(slice).into_owned();
        // Auf eine Zeichengrenze innerhalb der Grenze kürzen (lossy kann verlängern).
        while s.len() > MAX_PAYLOAD {
            s.pop();
        }
        s
    });
    let duration_ms = match kind {
        PingKind::Success | PingKind::Fail => hb
            .last_start_at
            .as_deref()
            .and_then(db::parse_ts)
            .map(|s| (now - s).num_milliseconds())
            .filter(|d| *d >= 0 && *d < 7 * 24 * 3600 * 1000),
        _ => None,
    };
    let kind_str = match kind {
        PingKind::Success => "success",
        PingKind::Fail => "fail",
        PingKind::Start => "start",
        PingKind::Log => "log",
    };
    let ua = headers
        .get(axum::http::header::USER_AGENT)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.chars().take(200).collect::<String>());

    sqlx::query(
        "INSERT INTO heartbeat_pings (heartbeat_id, received_at, kind, exit_code, duration_ms, payload,
            payload_truncated, source_ip, user_agent) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(hb.id)
    .bind(&now_s)
    .bind(kind_str)
    .bind(exit_code)
    .bind(duration_ms)
    .bind(&payload)
    .bind(truncated)
    .bind(&ip)
    .bind(&ua)
    .execute(&app.db)
    .await?;

    let paused = hb.status == "paused";
    let new_status = match (paused, kind) {
        (true, _) => "paused",
        (false, PingKind::Success) => "up",
        (false, PingKind::Fail) => "failed",
        (false, PingKind::Start | PingKind::Log) => hb.status.as_str(),
    };
    match kind {
        PingKind::Success => {
            let due = db::ts(now + chrono::Duration::seconds(hb.interval_seconds));
            sqlx::query(
                "UPDATE heartbeats SET status = ?, last_ping_at = ?, last_success_at = ?, last_exit_code = ?,
                    next_due_at = ?, last_start_at = NULL WHERE id = ?",
            )
            .bind(new_status)
            .bind(&now_s)
            .bind(&now_s)
            .bind(exit_code)
            .bind(due)
            .bind(hb.id)
            .execute(&app.db)
            .await?;
        }
        PingKind::Fail => {
            // Fällig bleibt der Job trotzdem: auch ein Fehlerping zählt als Lebenszeichen.
            let due = db::ts(now + chrono::Duration::seconds(hb.interval_seconds));
            sqlx::query(
                "UPDATE heartbeats SET status = ?, last_ping_at = ?, last_exit_code = ?, next_due_at = ?,
                    last_start_at = NULL WHERE id = ?",
            )
            .bind(new_status)
            .bind(&now_s)
            .bind(exit_code)
            .bind(due)
            .bind(hb.id)
            .execute(&app.db)
            .await?;
        }
        PingKind::Start => {
            sqlx::query("UPDATE heartbeats SET last_ping_at = ?, last_start_at = ? WHERE id = ?")
                .bind(&now_s)
                .bind(&now_s)
                .bind(hb.id)
                .execute(&app.db)
                .await?;
        }
        PingKind::Log => {
            sqlx::query("UPDATE heartbeats SET last_ping_at = ? WHERE id = ?")
                .bind(&now_s)
                .bind(hb.id)
                .execute(&app.db)
                .await?;
        }
    }

    if !paused {
        match kind {
            PingKind::Success => {
                app.alerts
                    .resolve_prefix_except(&format!("heartbeat:{}:", hb.id), &[])
                    .await?;
            }
            PingKind::Fail => {
                let msg = match exit_code {
                    Some(c) => format!("Der Job hat mit Exit-Code {c} gemeldet."),
                    None => "Der Job hat einen Fehler gemeldet.".into(),
                };
                app.alerts
                    .resolve(&format!("heartbeat:{}:missing", hb.id))
                    .await?;
                app.alerts
                    .fire(
                        AlertSpec::new(
                            "heartbeat",
                            hb.id,
                            format!("heartbeat:{}:failed", hb.id),
                            Severity::Critical,
                            format!("Heartbeat „{}“ meldet Fehler", hb.name),
                        )
                        .message(msg)
                        .labels(json!({ "heartbeat_id": hb.id, "exit_code": exit_code })),
                        true,
                    )
                    .await?;
            }
            PingKind::Start | PingKind::Log => {}
        }
    }

    app.live.publish(LiveEvent::HeartbeatPing {
        id: hb.id,
        name: hb.name.clone(),
        kind: kind_str.into(),
        status: new_status.into(),
    });
    Ok(true)
}
