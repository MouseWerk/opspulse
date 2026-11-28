//! Webhook-Relay: Quellen, Ziele, Routen, Events, Zustellungen.

use axum::Json;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::IntoResponse;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::audit::Entry;
use crate::auth::{CurrentUser, Role};
use crate::crypto::{constant_time_eq, random_token, sha256_hex};
use crate::db;
use crate::error::{ApiError, ApiJson, ApiPath, ApiQuery, ApiResult};
use crate::relay::{self, TargetKind, glob_match, validate_target_config};
use crate::state::AppState;

use super::{Page, base_url};

const SOURCE_TOKEN_PREFIX: &str = "opsrc_";

// --- Quellen -----------------------------------------------------------------

#[derive(Serialize, sqlx::FromRow)]
pub struct SourceRow {
    id: i64,
    slug: String,
    name: String,
    token_prefix: String,
    #[serde(serialize_with = "super::users::ser_bool")]
    enabled: i64,
    created_at: String,
    last_received_at: Option<String>,
}

fn source_json(r: &SourceRow, base: &str) -> Value {
    let mut v = serde_json::to_value(r).unwrap_or(json!({}));
    v["url"] = json!(format!("{base}/api/v1/events/{}", r.slug));
    v
}

pub async fn list_sources(
    State(app): State<AppState>,
    user: CurrentUser,
    headers: HeaderMap,
) -> ApiResult<Json<Value>> {
    user.require(Role::Operator)?;
    let rows: Vec<SourceRow> = sqlx::query_as(
        "SELECT id, slug, name, token_prefix, enabled, created_at, last_received_at FROM webhook_sources ORDER BY name",
    )
    .fetch_all(&app.db)
    .await?;
    let base = base_url(&app, &headers);
    Ok(Json(Value::Array(
        rows.iter().map(|r| source_json(r, &base)).collect(),
    )))
}

#[derive(Deserialize)]
pub struct SourceInput {
    slug: String,
    name: String,
    #[serde(default = "yes")]
    enabled: bool,
}

fn yes() -> bool {
    true
}

fn check_slug(s: &str) -> ApiResult<()> {
    if s.is_empty()
        || s.len() > 64
        || !s
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    {
        return Err(ApiError::validation(
            "Die Kennung besteht aus 1 bis 64 Kleinbuchstaben, Ziffern oder Bindestrichen.",
        ));
    }
    Ok(())
}

fn new_source_token() -> (String, String, String) {
    let token = format!("{SOURCE_TOKEN_PREFIX}{}", random_token());
    let prefix: String = token.chars().take(SOURCE_TOKEN_PREFIX.len() + 8).collect();
    let hash = sha256_hex(&token);
    (token, prefix, hash)
}

pub async fn create_source(
    State(app): State<AppState>,
    user: CurrentUser,
    headers: HeaderMap,
    ApiJson(input): ApiJson<SourceInput>,
) -> ApiResult<Json<Value>> {
    user.require(Role::Admin)?;
    let slug = input.slug.trim().to_string();
    check_slug(&slug)?;
    let name = input.name.trim();
    if name.is_empty() || name.len() > 200 {
        return Err(ApiError::validation("Der Name braucht 1 bis 200 Zeichen."));
    }
    let (token, prefix, hash) = new_source_token();
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO webhook_sources (slug, name, token_prefix, token_hash, enabled) VALUES (?, ?, ?, ?, ?) RETURNING id",
    )
    .bind(&slug)
    .bind(name)
    .bind(&prefix)
    .bind(&hash)
    .bind(input.enabled)
    .fetch_one(&app.db)
    .await
    .map_err(|e| match &e {
        sqlx::Error::Database(d) if d.is_unique_violation() => {
            ApiError::Conflict("Diese Kennung ist schon vergeben.".into())
        }
        _ => e.into(),
    })?;
    app.audit
        .record(
            &user.actor(),
            Entry::new("relay.source_create").target("webhook_source", id),
        )
        .await?;
    let base = base_url(&app, &headers);
    Ok(Json(json!({
        "id": id,
        "token": token,
        "url": format!("{base}/api/v1/events/{slug}"),
        "example": format!(
            "curl -fsS -X POST -H 'Authorization: Bearer {token}' -H 'Content-Type: application/json' \
             -H 'X-OpsPulse-Event: backup.finished' -d '{{\"title\":\"Backup fertig\",\"message\":\"42 GB\"}}' {base}/api/v1/events/{slug}"
        ),
    })))
}

pub async fn update_source(
    State(app): State<AppState>,
    user: CurrentUser,
    ApiPath(id): ApiPath<i64>,
    ApiJson(input): ApiJson<SourceInput>,
) -> ApiResult<Json<Value>> {
    user.require(Role::Admin)?;
    let name = input.name.trim();
    if name.is_empty() || name.len() > 200 {
        return Err(ApiError::validation("Der Name braucht 1 bis 200 Zeichen."));
    }
    let n = sqlx::query("UPDATE webhook_sources SET name = ?, enabled = ? WHERE id = ?")
        .bind(name)
        .bind(input.enabled)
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
            Entry::new("relay.source_update").target("webhook_source", id),
        )
        .await?;
    Ok(Json(json!({ "ok": true })))
}

pub async fn delete_source(
    State(app): State<AppState>,
    user: CurrentUser,
    ApiPath(id): ApiPath<i64>,
) -> ApiResult<Json<Value>> {
    user.require(Role::Admin)?;
    let n = sqlx::query("DELETE FROM webhook_sources WHERE id = ?")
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
            Entry::new("relay.source_delete").target("webhook_source", id),
        )
        .await?;
    Ok(Json(json!({ "ok": true })))
}

pub async fn rotate_source(
    State(app): State<AppState>,
    user: CurrentUser,
    ApiPath(id): ApiPath<i64>,
) -> ApiResult<Json<Value>> {
    user.require(Role::Admin)?;
    let (token, prefix, hash) = new_source_token();
    let n = sqlx::query("UPDATE webhook_sources SET token_prefix = ?, token_hash = ? WHERE id = ?")
        .bind(&prefix)
        .bind(&hash)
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
            Entry::new("relay.source_rotate").target("webhook_source", id),
        )
        .await?;
    Ok(Json(json!({ "token": token })))
}

// --- Ziele -------------------------------------------------------------------

#[derive(Serialize, sqlx::FromRow)]
pub struct TargetRow {
    id: i64,
    name: String,
    kind: String,
    config: String,
    #[sqlx(default)]
    has_secret: bool,
    #[serde(serialize_with = "super::users::ser_bool")]
    enabled: i64,
    created_at: String,
    updated_at: String,
}

fn target_json(r: &TargetRow) -> Value {
    let mut v = serde_json::to_value(r).unwrap_or(json!({}));
    v["config"] = serde_json::from_str(&r.config).unwrap_or(json!({}));
    v
}

const TARGET_COLUMNS: &str = "id, name, kind, config, (secret_ciphertext IS NOT NULL) AS has_secret, enabled, created_at, updated_at";

pub async fn list_targets(
    State(app): State<AppState>,
    user: CurrentUser,
) -> ApiResult<Json<Value>> {
    user.require(Role::Operator)?;
    let rows: Vec<TargetRow> = sqlx::query_as(&format!(
        "SELECT {TARGET_COLUMNS} FROM notification_targets ORDER BY name"
    ))
    .fetch_all(&app.db)
    .await?;
    Ok(Json(Value::Array(rows.iter().map(target_json).collect())))
}

#[derive(Deserialize)]
pub struct TargetInput {
    name: String,
    kind: TargetKind,
    config: Value,
    /// `None`: unverändert lassen; `Some("")`: entfernen; sonst setzen.
    secret: Option<String>,
    #[serde(default = "yes")]
    enabled: bool,
}

pub async fn create_target(
    State(app): State<AppState>,
    user: CurrentUser,
    ApiJson(input): ApiJson<TargetInput>,
) -> ApiResult<Json<Value>> {
    user.require(Role::Admin)?;
    let name = input.name.trim();
    if name.is_empty() || name.len() > 100 {
        return Err(ApiError::validation("Der Name braucht 1 bis 100 Zeichen."));
    }
    let secret = input.secret.filter(|s| !s.is_empty());
    validate_target_config(input.kind, &input.config, secret.is_some())
        .map_err(ApiError::validation)?;
    let sealed = secret.as_deref().map(|s| app.secrets.seal(s)).transpose()?;
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO notification_targets (name, kind, config, secret_ciphertext, secret_nonce, enabled)
         VALUES (?, ?, ?, ?, ?, ?) RETURNING id",
    )
    .bind(name)
    .bind(input.kind.as_str())
    .bind(input.config.to_string())
    .bind(sealed.as_ref().map(|s| s.0.clone()))
    .bind(sealed.as_ref().map(|s| s.1.clone()))
    .bind(input.enabled)
    .fetch_one(&app.db)
    .await
    .map_err(|e| match &e {
        sqlx::Error::Database(d) if d.is_unique_violation() => {
            ApiError::Conflict("Diesen Namen gibt es schon.".into())
        }
        _ => e.into(),
    })?;
    app.audit
        .record(
            &user.actor(),
            Entry::new("relay.target_create")
                .target("notification_target", id)
                .meta(json!({ "name": name, "kind": input.kind.as_str() })),
        )
        .await?;
    Ok(Json(json!({ "id": id })))
}

pub async fn update_target(
    State(app): State<AppState>,
    user: CurrentUser,
    ApiPath(id): ApiPath<i64>,
    ApiJson(input): ApiJson<TargetInput>,
) -> ApiResult<Json<Value>> {
    user.require(Role::Admin)?;
    let existing: Option<(String, Option<Vec<u8>>)> =
        sqlx::query_as("SELECT config, secret_ciphertext FROM notification_targets WHERE id = ?")
            .bind(id)
            .fetch_optional(&app.db)
            .await?;
    let (before_config, existing_secret) = existing.ok_or(ApiError::NotFound)?;
    let name = input.name.trim();
    if name.is_empty() || name.len() > 100 {
        return Err(ApiError::validation("Der Name braucht 1 bis 100 Zeichen."));
    }
    let will_have_secret = match &input.secret {
        None => existing_secret.is_some(),
        Some(s) => !s.is_empty(),
    };
    validate_target_config(input.kind, &input.config, will_have_secret)
        .map_err(ApiError::validation)?;
    let (set_secret, ct, nonce) = match &input.secret {
        None => (false, None, None),
        Some(s) if s.is_empty() => (true, None, None),
        Some(s) => {
            let (c, n) = app.secrets.seal(s)?;
            (true, Some(c), Some(n))
        }
    };
    sqlx::query(
        "UPDATE notification_targets SET name = ?, kind = ?, config = ?, enabled = ?, updated_at = ?,
            secret_ciphertext = CASE WHEN ? THEN ? ELSE secret_ciphertext END,
            secret_nonce = CASE WHEN ? THEN ? ELSE secret_nonce END
         WHERE id = ?",
    )
    .bind(name)
    .bind(input.kind.as_str())
    .bind(input.config.to_string())
    .bind(input.enabled)
    .bind(db::now())
    .bind(set_secret)
    .bind(ct)
    .bind(set_secret)
    .bind(nonce)
    .bind(id)
    .execute(&app.db)
    .await?;
    app.audit
        .record(
            &user.actor(),
            Entry::new("relay.target_update")
                .target("notification_target", id)
                .change(Some(before_config), Some(input.config.to_string()))
                .meta(json!({ "secret_changed": set_secret })),
        )
        .await?;
    Ok(Json(json!({ "ok": true })))
}

pub async fn delete_target(
    State(app): State<AppState>,
    user: CurrentUser,
    ApiPath(id): ApiPath<i64>,
) -> ApiResult<Json<Value>> {
    user.require(Role::Admin)?;
    let n = sqlx::query("DELETE FROM notification_targets WHERE id = ?")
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
            Entry::new("relay.target_delete").target("notification_target", id),
        )
        .await?;
    Ok(Json(json!({ "ok": true })))
}

/// Testnachricht an genau dieses Ziel.
pub async fn test_target(
    State(app): State<AppState>,
    user: CurrentUser,
    ApiPath(id): ApiPath<i64>,
) -> ApiResult<Json<Value>> {
    user.require(Role::Admin)?;
    let exists: Option<i64> =
        sqlx::query_scalar("SELECT id FROM notification_targets WHERE id = ?")
            .bind(id)
            .fetch_optional(&app.db)
            .await?;
    exists.ok_or(ApiError::NotFound)?;
    let event_id = relay::enqueue_event(
        &app.db,
        "system",
        None,
        "opspulse.test",
        None,
        &json!({
            "title": "Testnachricht von OpsPulse",
            "message": format!("Ausgelöst von {}. Wenn du das liest, funktioniert die Zustellung.", user.username),
        }),
        &[id],
    )
    .await?;
    app.audit
        .record(
            &user.actor(),
            Entry::new("relay.target_test").target("notification_target", id),
        )
        .await?;
    Ok(Json(json!({ "event_id": event_id })))
}

// --- Routen ------------------------------------------------------------------

#[derive(Serialize, sqlx::FromRow)]
pub struct RouteRow {
    id: i64,
    source_id: i64,
    source_name: String,
    target_id: i64,
    target_name: String,
    event_type_pattern: String,
    #[serde(serialize_with = "super::users::ser_bool")]
    enabled: i64,
}

pub async fn list_routes(
    State(app): State<AppState>,
    user: CurrentUser,
) -> ApiResult<Json<Vec<RouteRow>>> {
    user.require(Role::Operator)?;
    Ok(Json(
        sqlx::query_as(
            "SELECT r.id, r.source_id, s.name AS source_name, r.target_id, t.name AS target_name,
                    r.event_type_pattern, r.enabled
             FROM webhook_routes r JOIN webhook_sources s ON s.id = r.source_id
             JOIN notification_targets t ON t.id = r.target_id ORDER BY s.name, t.name",
        )
        .fetch_all(&app.db)
        .await?,
    ))
}

#[derive(Deserialize)]
pub struct RouteInput {
    source_id: i64,
    target_id: i64,
    #[serde(default = "star")]
    event_type_pattern: String,
}

fn star() -> String {
    "*".into()
}

pub async fn create_route(
    State(app): State<AppState>,
    user: CurrentUser,
    ApiJson(input): ApiJson<RouteInput>,
) -> ApiResult<Json<Value>> {
    user.require(Role::Admin)?;
    let p = input.event_type_pattern.trim();
    if p.is_empty() || p.len() > 200 || p.chars().any(char::is_whitespace) {
        return Err(ApiError::validation(
            "Das Muster braucht 1 bis 200 Zeichen ohne Leerzeichen.",
        ));
    }
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO webhook_routes (source_id, target_id, event_type_pattern) VALUES (?, ?, ?) RETURNING id",
    )
    .bind(input.source_id)
    .bind(input.target_id)
    .bind(p)
    .fetch_one(&app.db)
    .await
    .map_err(|e| match &e {
        sqlx::Error::Database(d) if d.is_unique_violation() => {
            ApiError::Conflict("Diese Route gibt es schon.".into())
        }
        sqlx::Error::Database(d) if d.is_foreign_key_violation() => {
            ApiError::validation("Quelle oder Ziel existiert nicht.")
        }
        _ => e.into(),
    })?;
    app.audit
        .record(
            &user.actor(),
            Entry::new("relay.route_create").target("webhook_route", id),
        )
        .await?;
    Ok(Json(json!({ "id": id })))
}

pub async fn delete_route(
    State(app): State<AppState>,
    user: CurrentUser,
    ApiPath(id): ApiPath<i64>,
) -> ApiResult<Json<Value>> {
    user.require(Role::Admin)?;
    let n = sqlx::query("DELETE FROM webhook_routes WHERE id = ?")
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
            Entry::new("relay.route_delete").target("webhook_route", id),
        )
        .await?;
    Ok(Json(json!({ "ok": true })))
}

// --- Events und Zustellungen ---------------------------------------------------

#[derive(Deserialize)]
pub struct EventFilter {
    limit: Option<i64>,
    before_id: Option<i64>,
    origin: Option<String>,
    /// `pending`, `failed`, `dead`, `delivered`
    status: Option<String>,
}

pub async fn list_events(
    State(app): State<AppState>,
    user: CurrentUser,
    ApiQuery(f): ApiQuery<EventFilter>,
) -> ApiResult<Json<Value>> {
    user.require(Role::Operator)?;
    let page = Page {
        limit: f.limit,
        before_id: f.before_id,
    };
    #[derive(Serialize, sqlx::FromRow)]
    struct Row {
        id: i64,
        origin: String,
        source_id: Option<i64>,
        source_name: Option<String>,
        event_type: String,
        received_at: String,
        deliveries: i64,
        delivered: i64,
        pending: i64,
        failed: i64,
        dead: i64,
    }
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT e.id, e.origin, e.source_id, s.name AS source_name, e.event_type, e.received_at,
                COUNT(d.id) AS deliveries,
                COALESCE(SUM(d.status = 'delivered'), 0) AS delivered,
                COALESCE(SUM(d.status IN ('pending', 'in_flight')), 0) AS pending,
                COALESCE(SUM(d.status = 'failed'), 0) AS failed,
                COALESCE(SUM(d.status = 'dead'), 0) AS dead
         FROM events e LEFT JOIN webhook_sources s ON s.id = e.source_id
         LEFT JOIN deliveries d ON d.event_id = e.id
         WHERE e.id < ? AND (? IS NULL OR e.origin = ?)
         GROUP BY e.id
         HAVING (? IS NULL
            OR (? = 'pending' AND SUM(d.status IN ('pending', 'in_flight')) > 0)
            OR (? = 'failed' AND SUM(d.status = 'failed') > 0)
            OR (? = 'dead' AND SUM(d.status = 'dead') > 0)
            OR (? = 'delivered' AND COUNT(d.id) > 0 AND SUM(d.status = 'delivered') = COUNT(d.id)))
         ORDER BY e.id DESC LIMIT ?",
    )
    .bind(page.before())
    .bind(&f.origin)
    .bind(&f.origin)
    .bind(&f.status)
    .bind(&f.status)
    .bind(&f.status)
    .bind(&f.status)
    .bind(&f.status)
    .bind(page.limit(100, 500))
    .fetch_all(&app.db)
    .await?;
    Ok(Json(
        serde_json::to_value(rows).map_err(|e| ApiError::Internal(e.into()))?,
    ))
}

pub async fn event_detail(
    State(app): State<AppState>,
    user: CurrentUser,
    ApiPath(id): ApiPath<i64>,
) -> ApiResult<Json<Value>> {
    user.require(Role::Operator)?;
    let ev: Option<(String, Option<i64>, String, Option<String>, String, String)> = sqlx::query_as(
        "SELECT origin, source_id, event_type, idempotency_key, payload, received_at FROM events WHERE id = ?",
    )
    .bind(id)
    .fetch_optional(&app.db)
    .await?;
    let (origin, source_id, event_type, idem, payload, received_at) =
        ev.ok_or(ApiError::NotFound)?;
    #[derive(Serialize, sqlx::FromRow)]
    struct Delivery {
        id: i64,
        target_id: i64,
        target_name: Option<String>,
        target_kind: Option<String>,
        status: String,
        attempt_count: i64,
        max_attempts: i64,
        next_attempt_at: String,
        last_attempt_at: Option<String>,
        last_http_status: Option<i64>,
        last_error: Option<String>,
        delivered_at: Option<String>,
    }
    let deliveries: Vec<Delivery> = sqlx::query_as(
        "SELECT d.id, d.target_id, t.name AS target_name, t.kind AS target_kind, d.status, d.attempt_count,
                d.max_attempts, d.next_attempt_at, d.last_attempt_at, d.last_http_status, d.last_error, d.delivered_at
         FROM deliveries d LEFT JOIN notification_targets t ON t.id = d.target_id WHERE d.event_id = ? ORDER BY d.id",
    )
    .bind(id)
    .fetch_all(&app.db)
    .await?;
    let mut out = Vec::new();
    for d in deliveries {
        let attempts: Vec<(String, i64, Option<i64>, Option<String>, Option<String>)> = sqlx::query_as(
            "SELECT attempted_at, duration_ms, http_status, error, response_excerpt FROM delivery_attempts
             WHERE delivery_id = ? ORDER BY id",
        )
        .bind(d.id)
        .fetch_all(&app.db)
        .await?;
        let mut v = serde_json::to_value(&d).unwrap_or(json!({}));
        v["attempts"] = json!(attempts
            .into_iter()
            .map(|(t, ms, st, err, resp)| json!({ "attempted_at": t, "duration_ms": ms, "http_status": st, "error": err, "response_excerpt": resp }))
            .collect::<Vec<_>>());
        out.push(v);
    }
    Ok(Json(json!({
        "id": id,
        "origin": origin,
        "source_id": source_id,
        "event_type": event_type,
        "idempotency_key": idem,
        "payload": serde_json::from_str::<Value>(&payload).unwrap_or(Value::Null),
        "received_at": received_at,
        "deliveries": out,
    })))
}

pub async fn retry_delivery(
    State(app): State<AppState>,
    user: CurrentUser,
    ApiPath(id): ApiPath<i64>,
) -> ApiResult<Json<Value>> {
    user.require(Role::Operator)?;
    let n = sqlx::query(
        "UPDATE deliveries SET status = 'pending', next_attempt_at = ?, max_attempts = MAX(max_attempts, attempt_count + 1)
         WHERE id = ? AND status IN ('failed', 'dead')",
    )
    .bind(db::now())
    .bind(id)
    .execute(&app.db)
    .await?
    .rows_affected();
    if n == 0 {
        return Err(ApiError::Conflict(
            "Nur fehlgeschlagene Zustellungen lassen sich erneut senden.".into(),
        ));
    }
    app.audit
        .record(
            &user.actor(),
            Entry::new("relay.delivery_retry").target("delivery", id),
        )
        .await?;
    Ok(Json(json!({ "ok": true })))
}

// --- Eingang -----------------------------------------------------------------

#[derive(sqlx::FromRow)]
struct SourceAuth {
    id: i64,
    token_hash: String,
    enabled: i64,
}

/// `POST /api/v1/events/{slug}` mit `Authorization: Bearer opsrc_...`.
pub async fn inbound(
    State(app): State<AppState>,
    ApiPath(slug): ApiPath<String>,
    headers: HeaderMap,
    body: Bytes,
) -> impl IntoResponse {
    let reply = |status: StatusCode, msg: &str| {
        (status, Json(json!({ "error": { "code": msg } }))).into_response()
    };
    if !app.limiter.check(
        &format!("inbound:{slug}"),
        600,
        std::time::Duration::from_secs(60),
    ) {
        return reply(StatusCode::TOO_MANY_REQUESTS, "rate_limited");
    }
    let source: Option<SourceAuth> =
        match sqlx::query_as("SELECT id, token_hash, enabled FROM webhook_sources WHERE slug = ?")
            .bind(&slug)
            .fetch_optional(&app.db)
            .await
        {
            Ok(s) => s,
            Err(e) => {
                tracing::error!(error = %e, "inbound lookup failed");
                return reply(StatusCode::INTERNAL_SERVER_ERROR, "internal");
            }
        };
    let token = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .unwrap_or("");
    let Some(source) =
        source.filter(|s| constant_time_eq(sha256_hex(token).as_bytes(), s.token_hash.as_bytes()))
    else {
        return reply(StatusCode::UNAUTHORIZED, "unauthorized");
    };
    if source.enabled == 0 {
        return reply(StatusCode::FORBIDDEN, "source_disabled");
    }
    let payload: Value = match serde_json::from_slice(&body) {
        Ok(v @ Value::Object(_)) => v,
        _ => return reply(StatusCode::BAD_REQUEST, "body_must_be_json_object"),
    };
    let event_type = headers
        .get("x-opspulse-event")
        .and_then(|v| v.to_str().ok())
        .map(str::to_string)
        .or_else(|| {
            payload
                .get("type")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .unwrap_or_else(|| "event".into());
    if event_type.is_empty() || event_type.len() > 200 || event_type.chars().any(|c| c.is_control())
    {
        return reply(StatusCode::BAD_REQUEST, "invalid_event_type");
    }
    let idem = headers
        .get("idempotency-key")
        .and_then(|v| v.to_str().ok())
        .filter(|k| !k.is_empty() && k.len() <= 200)
        .map(str::to_string);

    if let Some(k) = &idem {
        let existing: Result<Option<i64>, _> =
            sqlx::query_scalar("SELECT id FROM events WHERE source_id = ? AND idempotency_key = ?")
                .bind(source.id)
                .bind(k)
                .fetch_optional(&app.db)
                .await;
        if let Ok(Some(id)) = existing {
            return (StatusCode::OK, Json(json!({ "id": id, "duplicate": true }))).into_response();
        }
    }

    let routes: Vec<(i64, String)> = match sqlx::query_as(
        "SELECT r.target_id, r.event_type_pattern FROM webhook_routes r
         JOIN notification_targets t ON t.id = r.target_id AND t.enabled = 1
         WHERE r.source_id = ? AND r.enabled = 1",
    )
    .bind(source.id)
    .fetch_all(&app.db)
    .await
    {
        Ok(r) => r,
        Err(e) => {
            tracing::error!(error = %e, "inbound routes failed");
            return reply(StatusCode::INTERNAL_SERVER_ERROR, "internal");
        }
    };
    let mut targets: Vec<i64> = routes
        .into_iter()
        .filter(|(_, p)| glob_match(p, &event_type))
        .map(|(t, _)| t)
        .collect();
    targets.sort_unstable();
    targets.dedup();

    match relay::enqueue_event(
        &app.db,
        "inbound",
        Some(source.id),
        &event_type,
        idem.as_deref(),
        &payload,
        &targets,
    )
    .await
    {
        Ok(id) => {
            let _ = sqlx::query("UPDATE webhook_sources SET last_received_at = ? WHERE id = ?")
                .bind(db::now())
                .bind(source.id)
                .execute(&app.db)
                .await;
            (
                StatusCode::ACCEPTED,
                Json(json!({ "id": id, "deliveries": targets.len() })),
            )
                .into_response()
        }
        Err(sqlx::Error::Database(d)) if d.is_unique_violation() => {
            (StatusCode::OK, Json(json!({ "duplicate": true }))).into_response()
        }
        Err(e) => {
            tracing::error!(error = %e, "inbound enqueue failed");
            reply(StatusCode::INTERNAL_SERVER_ERROR, "internal")
        }
    }
}
