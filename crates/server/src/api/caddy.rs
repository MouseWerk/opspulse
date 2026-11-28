//! Caddy: Konfiguration, Prüfung, Anwenden, Verlauf, Rollback, Routen.

use axum::Json;
use axum::extract::State;
use opspulse_shared::model::caddy::{CaddyConfigFile, MAX_CADDYFILE_BYTES};
use opspulse_shared::names::Sha256Hex;
use opspulse_shared::{AgentErrorCode, AgentRequest};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::agent::AgentCallError;
use crate::audit::Entry;
use crate::auth::{CurrentUser, Role};
use crate::caddy_routes::{self, Route, TlsMode};
use crate::db;
use crate::error::{ApiError, ApiJson, ApiPath, ApiQuery, ApiResult};
use crate::state::AppState;

use super::host::passthrough;
use super::{Page, b, ensure_writable};

pub async fn status(State(app): State<AppState>, _u: CurrentUser) -> ApiResult<Json<Value>> {
    passthrough(&app, AgentRequest::CaddyStatus).await
}

#[derive(sqlx::FromRow)]
struct CaddyState {
    active_snapshot_id: Option<i64>,
    host_sha256: Option<String>,
}

/// Liest die Datei vom Host und gleicht sie mit dem Verlauf ab. Wurde sie
/// außerhalb von OpsPulse geändert, entsteht ein Snapshot `external`.
pub async fn sync_host(app: &AppState) -> ApiResult<(CaddyConfigFile, i64, bool)> {
    let file = app.agent.caddy_read().await?;
    let state: CaddyState =
        sqlx::query_as("SELECT active_snapshot_id, host_sha256 FROM caddy_state WHERE id = 1")
            .fetch_one(&app.db)
            .await?;
    let sha = file.sha256.as_str().to_string();
    if state.host_sha256.as_deref() == Some(sha.as_str()) {
        if let Some(active) = state.active_snapshot_id {
            return Ok((file, active, false));
        }
    }
    let known: Option<i64> = sqlx::query_scalar(
        "SELECT id FROM caddy_snapshots WHERE sha256 = ? AND apply_status = 'applied' ORDER BY id DESC LIMIT 1",
    )
    .bind(&sha)
    .fetch_optional(&app.db)
    .await?;
    let first_sync = state.host_sha256.is_none();
    let (id, external) = match known {
        Some(id) if !first_sync => (id, false),
        _ => {
            let source = if first_sync { "import" } else { "external" };
            let now = db::now();
            let id: i64 = sqlx::query_scalar(
                "INSERT INTO caddy_snapshots (author_name, source, comment, content, sha256, size_bytes,
                    parent_id, validation_status, apply_status, applied_at)
                 VALUES ('host', ?, ?, ?, ?, ?, ?, 'skipped', 'applied', ?) RETURNING id",
            )
            .bind(source)
            .bind(if first_sync {
                "Erster Stand vom Host übernommen"
            } else {
                "Außerhalb von OpsPulse geändert"
            })
            .bind(&file.content)
            .bind(&sha)
            .bind(file.content.len() as i64)
            .bind(state.active_snapshot_id)
            .bind(&now)
            .fetch_one(&app.db)
            .await?;
            if !first_sync {
                let before = match state.active_snapshot_id {
                    Some(a) => {
                        sqlx::query_scalar("SELECT content FROM caddy_snapshots WHERE id = ?")
                            .bind(a)
                            .fetch_optional(&app.db)
                            .await?
                    }
                    None => None,
                };
                app.audit
                    .record(
                        &crate::audit::Actor::system(),
                        Entry::new("caddy.external_change")
                            .target("caddy_snapshot", id)
                            .change(before, Some(file.content.clone())),
                    )
                    .await?;
            }
            (id, !first_sync)
        }
    };
    sqlx::query("UPDATE caddy_state SET active_snapshot_id = ?, host_sha256 = ?, last_synced_at = ? WHERE id = 1")
        .bind(id)
        .bind(&sha)
        .bind(db::now())
        .execute(&app.db)
        .await?;
    Ok((file, id, external))
}

pub async fn config(State(app): State<AppState>, _u: CurrentUser) -> ApiResult<Json<Value>> {
    let (file, active, external) = sync_host(&app).await?;
    Ok(Json(json!({
        "path": file.path,
        "content": file.content,
        "sha256": file.sha256,
        "modified_at": file.modified_at,
        "active_snapshot_id": active,
        "external_change_detected": external,
    })))
}

#[derive(Deserialize)]
pub struct ValidateRequest {
    caddyfile: String,
}

pub async fn validate(
    State(app): State<AppState>,
    user: CurrentUser,
    ApiJson(req): ApiJson<ValidateRequest>,
) -> ApiResult<Json<Value>> {
    user.require(Role::Operator)?;
    if req.caddyfile.len() > MAX_CADDYFILE_BYTES {
        return Err(ApiError::PayloadTooLarge);
    }
    let v = app.agent.caddy_validate(req.caddyfile).await?;
    Ok(Json(
        serde_json::to_value(v).map_err(|e| ApiError::Internal(e.into()))?,
    ))
}

#[derive(Deserialize)]
pub struct ApplyRequest {
    caddyfile: String,
    /// Hash der Fassung, auf der die Änderung beruht (aus `GET /caddy/config`).
    base_sha256: String,
    #[serde(default)]
    comment: String,
}

pub async fn apply(
    State(app): State<AppState>,
    user: CurrentUser,
    ApiJson(req): ApiJson<ApplyRequest>,
) -> ApiResult<Json<Value>> {
    user.require(Role::Admin)?;
    ensure_writable(&app)?;
    let base = Sha256Hex::parse(req.base_sha256)?;
    let r = do_apply(
        &app,
        &user,
        req.caddyfile,
        Some(base),
        "editor",
        req.comment,
        None,
    )
    .await?;
    Ok(Json(r))
}

/// Gemeinsamer Weg für Editor, Routen und Rollback.
async fn do_apply(
    app: &AppState,
    user: &CurrentUser,
    content: String,
    base: Option<Sha256Hex>,
    source: &'static str,
    comment: String,
    rollback_of: Option<i64>,
) -> ApiResult<Value> {
    if content.len() > MAX_CADDYFILE_BYTES {
        return Err(ApiError::PayloadTooLarge);
    }
    if comment.len() > 500 {
        return Err(ApiError::validation(
            "Der Kommentar hat höchstens 500 Zeichen.",
        ));
    }
    let (current, active_id, _) = sync_host(app).await?;
    if let Some(b) = &base {
        if b != &current.sha256 {
            return Err(ApiError::Conflict(
                "Die Caddyfile wurde inzwischen geändert. Lade die aktuelle Fassung und übertrage deine Änderung erneut.".into(),
            ));
        }
    }
    if content == current.content {
        return Err(ApiError::validation(
            "Keine Änderung gegenüber der aktiven Fassung.",
        ));
    }
    let sha = Sha256Hex::digest(content.as_bytes());
    let entry = Entry::new("caddy.apply")
        .target("caddyfile", &current.path)
        .change(Some(current.content.clone()), Some(content.clone()))
        .meta(json!({ "source": source, "comment": comment, "rollback_of": rollback_of }));

    let insert = |validation_status: &'static str,
                  validation_output: String,
                  apply_status: &'static str,
                  apply_error: Option<String>,
                  reload_method: Option<&'static str>| {
        let app = app.clone();
        let content = content.clone();
        let sha = sha.clone();
        let comment = comment.clone();
        let author = user.username.clone();
        let uid = user.id;
        async move {
            let applied_at = (apply_status == "applied").then(db::now);
            sqlx::query_scalar::<_, i64>(
                "INSERT INTO caddy_snapshots (created_by_user_id, author_name, source, comment, content, sha256,
                    size_bytes, parent_id, rollback_of_id, validation_status, validation_output, apply_status,
                    apply_error, applied_at, reload_method)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?) RETURNING id",
            )
            .bind(uid)
            .bind(author)
            .bind(source)
            .bind(comment)
            .bind(&content)
            .bind(sha.as_str())
            .bind(content.len() as i64)
            .bind(active_id)
            .bind(rollback_of)
            .bind(validation_status)
            .bind(validation_output)
            .bind(apply_status)
            .bind(apply_error)
            .bind(applied_at)
            .bind(reload_method)
            .fetch_one(&app.db)
            .await
        }
    };

    match app
        .agent
        .caddy_apply(content.clone(), Some(current.sha256.clone()))
        .await
    {
        Ok(result) => {
            let method = match result.reload_method {
                opspulse_shared::model::caddy::ReloadMethod::AdminApi => "admin_api",
                opspulse_shared::model::caddy::ReloadMethod::Systemd => "systemd",
            };
            let id = insert(
                "valid",
                result.validation.output.clone(),
                "applied",
                None,
                Some(method),
            )
            .await?;
            sqlx::query("UPDATE caddy_state SET active_snapshot_id = ?, host_sha256 = ?, last_synced_at = ? WHERE id = 1")
                .bind(id)
                .bind(result.new_sha256.as_str())
                .bind(db::now())
                .execute(&app.db)
                .await?;
            app.audit
                .record(&user.actor(), entry.meta(json!({ "source": source, "comment": comment, "snapshot_id": id, "rollback_of": rollback_of })))
                .await?;
            Ok(json!({ "snapshot_id": id, "result": result }))
        }
        Err(AgentCallError::Remote(e)) if e.code == AgentErrorCode::ValidationFailed => {
            let output = e
                .details
                .as_ref()
                .and_then(|d| d.get("output").and_then(Value::as_str).map(str::to_string))
                .unwrap_or_else(|| e.message.clone());
            let id = insert("invalid", output.clone(), "not_applied", None, None).await?;
            app.audit
                .record(
                    &user.actor(),
                    entry
                        .failed()
                        .meta(json!({ "reason": "validation_failed", "snapshot_id": id })),
                )
                .await?;
            Err(ApiError::Validation {
                message: "Caddy hat die Konfiguration abgelehnt. Es wurde nichts geändert.".into(),
                details: Some(json!({ "output": output, "snapshot_id": id })),
            })
        }
        Err(e) => {
            let id = insert(
                "skipped",
                String::new(),
                "failed",
                Some(e.to_string()),
                None,
            )
            .await?;
            app.audit
                .record(
                    &user.actor(),
                    entry
                        .failed()
                        .meta(json!({ "error": e.to_string(), "snapshot_id": id })),
                )
                .await?;
            Err(e.into())
        }
    }
}

#[derive(Serialize, sqlx::FromRow)]
pub struct SnapshotSummary {
    id: i64,
    created_at: String,
    created_by_user_id: Option<i64>,
    author_name: String,
    source: String,
    comment: String,
    sha256: String,
    size_bytes: i64,
    parent_id: Option<i64>,
    rollback_of_id: Option<i64>,
    validation_status: String,
    apply_status: String,
    apply_error: Option<String>,
    applied_at: Option<String>,
    reload_method: Option<String>,
    #[serde(serialize_with = "super::users::ser_bool")]
    is_active: i64,
}

pub async fn list_snapshots(
    State(app): State<AppState>,
    _u: CurrentUser,
    ApiQuery(p): ApiQuery<Page>,
) -> ApiResult<Json<Vec<SnapshotSummary>>> {
    let rows = sqlx::query_as(
        "SELECT s.id, s.created_at, s.created_by_user_id, s.author_name, s.source, s.comment, s.sha256,
                s.size_bytes, s.parent_id, s.rollback_of_id, s.validation_status, s.apply_status, s.apply_error,
                s.applied_at, s.reload_method,
                (s.id = (SELECT active_snapshot_id FROM caddy_state WHERE id = 1)) AS is_active
         FROM caddy_snapshots s WHERE s.id < ? ORDER BY s.id DESC LIMIT ?",
    )
    .bind(p.before())
    .bind(p.limit(50, 500))
    .fetch_all(&app.db)
    .await?;
    Ok(Json(rows))
}

pub async fn snapshot(
    State(app): State<AppState>,
    _u: CurrentUser,
    ApiPath(id): ApiPath<i64>,
) -> ApiResult<Json<Value>> {
    let row: Option<(String, Option<i64>)> =
        sqlx::query_as("SELECT content, parent_id FROM caddy_snapshots WHERE id = ?")
            .bind(id)
            .fetch_optional(&app.db)
            .await?;
    let (content, parent) = row.ok_or(ApiError::NotFound)?;
    let parent_content: Option<String> = match parent {
        Some(p) => {
            sqlx::query_scalar("SELECT content FROM caddy_snapshots WHERE id = ?")
                .bind(p)
                .fetch_optional(&app.db)
                .await?
        }
        None => None,
    };
    let summary: SnapshotSummary = sqlx::query_as(
        "SELECT s.id, s.created_at, s.created_by_user_id, s.author_name, s.source, s.comment, s.sha256,
                s.size_bytes, s.parent_id, s.rollback_of_id, s.validation_status, s.apply_status, s.apply_error,
                s.applied_at, s.reload_method,
                (s.id = (SELECT active_snapshot_id FROM caddy_state WHERE id = 1)) AS is_active
         FROM caddy_snapshots s WHERE s.id = ?",
    )
    .bind(id)
    .fetch_one(&app.db)
    .await?;
    let validation_output: String =
        sqlx::query_scalar("SELECT validation_output FROM caddy_snapshots WHERE id = ?")
            .bind(id)
            .fetch_one(&app.db)
            .await?;
    let diff = parent_content.as_deref().map(|p| {
        crate::diff::unified(
            p,
            &content,
            &format!("#{}", parent.unwrap_or_default()),
            &format!("#{id}"),
        )
    });
    let mut v = serde_json::to_value(summary).map_err(|e| ApiError::Internal(e.into()))?;
    v["content"] = json!(content);
    v["validation_output"] = json!(validation_output);
    v["diff_from_parent"] = json!(diff);
    Ok(Json(v))
}

#[derive(Deserialize, Default)]
pub struct RollbackRequest {
    #[serde(default)]
    comment: String,
}

pub async fn rollback(
    State(app): State<AppState>,
    user: CurrentUser,
    ApiPath(id): ApiPath<i64>,
    body: Option<axum::Json<RollbackRequest>>,
) -> ApiResult<Json<Value>> {
    user.require(Role::Admin)?;
    ensure_writable(&app)?;
    let content: Option<String> =
        sqlx::query_scalar("SELECT content FROM caddy_snapshots WHERE id = ?")
            .bind(id)
            .fetch_optional(&app.db)
            .await?;
    let content = content.ok_or(ApiError::NotFound)?;
    let comment = body
        .map(|b| b.0.comment)
        .filter(|c| !c.trim().is_empty())
        .unwrap_or_else(|| format!("Zurück auf Stand #{id}"));
    let r = do_apply(&app, &user, content, None, "rollback", comment, Some(id)).await?;
    Ok(Json(r))
}

pub async fn certificates(State(app): State<AppState>, _u: CurrentUser) -> ApiResult<Json<Value>> {
    passthrough(&app, AgentRequest::CaddyCertificates).await
}

// --- Routen ------------------------------------------------------------------

#[derive(Serialize, sqlx::FromRow)]
pub struct RouteRow {
    id: i64,
    domain: String,
    path_matcher: String,
    upstream: String,
    source_container: Option<String>,
    tls_mode: String,
    #[serde(serialize_with = "super::users::ser_bool")]
    enable_compression: i64,
    #[serde(serialize_with = "super::users::ser_bool")]
    websocket_friendly: i64,
    #[serde(serialize_with = "super::users::ser_bool")]
    enabled: i64,
    sort_order: i64,
    note: String,
    created_at: String,
    updated_at: String,
}

impl RouteRow {
    fn to_route(&self) -> Route {
        Route {
            domain: self.domain.clone(),
            path_matcher: self.path_matcher.clone(),
            upstream: self.upstream.clone(),
            tls_mode: TlsMode::parse(&self.tls_mode).unwrap_or(TlsMode::Auto),
            enable_compression: b(self.enable_compression),
            websocket_friendly: b(self.websocket_friendly),
        }
    }
}

pub async fn list_routes(
    State(app): State<AppState>,
    _u: CurrentUser,
) -> ApiResult<Json<Vec<RouteRow>>> {
    Ok(Json(
        sqlx::query_as("SELECT * FROM proxy_routes ORDER BY domain, sort_order, path_matcher")
            .fetch_all(&app.db)
            .await?,
    ))
}

#[derive(Deserialize)]
pub struct RouteInput {
    domain: String,
    #[serde(default)]
    path_matcher: String,
    upstream: String,
    source_container: Option<String>,
    tls_mode: TlsMode,
    #[serde(default = "yes")]
    enable_compression: bool,
    #[serde(default = "yes")]
    websocket_friendly: bool,
    #[serde(default = "yes")]
    enabled: bool,
    #[serde(default)]
    note: String,
}

fn yes() -> bool {
    true
}

impl RouteInput {
    fn normalized(mut self) -> ApiResult<Self> {
        self.domain = self.domain.trim().to_ascii_lowercase();
        self.path_matcher = self.path_matcher.trim().to_string();
        self.upstream = self
            .upstream
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let r = Route {
            domain: self.domain.clone(),
            path_matcher: self.path_matcher.clone(),
            upstream: self.upstream.clone(),
            tls_mode: self.tls_mode,
            enable_compression: self.enable_compression,
            websocket_friendly: self.websocket_friendly,
        };
        caddy_routes::validate(&r).map_err(ApiError::validation)?;
        if self.note.len() > 500 {
            return Err(ApiError::validation("Die Notiz hat höchstens 500 Zeichen."));
        }
        Ok(self)
    }
}

fn unique_conflict(e: sqlx::Error) -> ApiError {
    match &e {
        sqlx::Error::Database(d) if d.is_unique_violation() => {
            ApiError::Conflict("Für diese Domain und diesen Pfad gibt es schon eine Route.".into())
        }
        _ => e.into(),
    }
}

pub async fn create_route(
    State(app): State<AppState>,
    user: CurrentUser,
    ApiJson(input): ApiJson<RouteInput>,
) -> ApiResult<Json<Value>> {
    user.require(Role::Admin)?;
    let r = input.normalized()?;
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO proxy_routes (domain, path_matcher, upstream, source_container, tls_mode, enable_compression,
            websocket_friendly, enabled, note) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?) RETURNING id",
    )
    .bind(&r.domain)
    .bind(&r.path_matcher)
    .bind(&r.upstream)
    .bind(&r.source_container)
    .bind(r.tls_mode.as_str())
    .bind(r.enable_compression)
    .bind(r.websocket_friendly)
    .bind(r.enabled)
    .bind(&r.note)
    .fetch_one(&app.db)
    .await
    .map_err(unique_conflict)?;
    app.audit
        .record(
            &user.actor(),
            Entry::new("caddy.route_create")
                .target("proxy_route", id)
                .meta(
                    json!({ "domain": r.domain, "path": r.path_matcher, "upstream": r.upstream }),
                ),
        )
        .await?;
    Ok(Json(json!({ "id": id, "pending_apply": true })))
}

pub async fn update_route(
    State(app): State<AppState>,
    user: CurrentUser,
    ApiPath(id): ApiPath<i64>,
    ApiJson(input): ApiJson<RouteInput>,
) -> ApiResult<Json<Value>> {
    user.require(Role::Admin)?;
    let r = input.normalized()?;
    let before: Option<RouteRow> = sqlx::query_as("SELECT * FROM proxy_routes WHERE id = ?")
        .bind(id)
        .fetch_optional(&app.db)
        .await?;
    let before = before.ok_or(ApiError::NotFound)?;
    sqlx::query(
        "UPDATE proxy_routes SET domain = ?, path_matcher = ?, upstream = ?, source_container = ?, tls_mode = ?,
            enable_compression = ?, websocket_friendly = ?, enabled = ?, note = ?, updated_at = ? WHERE id = ?",
    )
    .bind(&r.domain)
    .bind(&r.path_matcher)
    .bind(&r.upstream)
    .bind(&r.source_container)
    .bind(r.tls_mode.as_str())
    .bind(r.enable_compression)
    .bind(r.websocket_friendly)
    .bind(r.enabled)
    .bind(&r.note)
    .bind(db::now())
    .bind(id)
    .execute(&app.db)
    .await
    .map_err(unique_conflict)?;
    let after: RouteRow = sqlx::query_as("SELECT * FROM proxy_routes WHERE id = ?")
        .bind(id)
        .fetch_one(&app.db)
        .await?;
    app.audit
        .record(
            &user.actor(),
            Entry::new("caddy.route_update")
                .target("proxy_route", id)
                .change(
                    serde_json::to_string_pretty(&before).ok(),
                    serde_json::to_string_pretty(&after).ok(),
                ),
        )
        .await?;
    Ok(Json(json!({ "id": id, "pending_apply": true })))
}

pub async fn delete_route(
    State(app): State<AppState>,
    user: CurrentUser,
    ApiPath(id): ApiPath<i64>,
) -> ApiResult<Json<Value>> {
    user.require(Role::Admin)?;
    let n = sqlx::query("DELETE FROM proxy_routes WHERE id = ?")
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
            Entry::new("caddy.route_delete").target("proxy_route", id),
        )
        .await?;
    Ok(Json(json!({ "ok": true, "pending_apply": true })))
}

async fn rendered(app: &AppState) -> ApiResult<(CaddyConfigFile, String)> {
    let rows: Vec<RouteRow> = sqlx::query_as(
        "SELECT * FROM proxy_routes WHERE enabled = 1 ORDER BY domain, sort_order, path_matcher",
    )
    .fetch_all(&app.db)
    .await?;
    let routes: Vec<Route> = rows.iter().map(RouteRow::to_route).collect();
    let (current, _, _) = sync_host(app).await?;
    let next = caddy_routes::splice(&current.content, &caddy_routes::render(&routes))
        .map_err(ApiError::validation)?;
    Ok((current, next))
}

/// Zeigt, wie die Caddyfile mit den aktuellen Routen aussähe.
pub async fn preview_routes(
    State(app): State<AppState>,
    user: CurrentUser,
) -> ApiResult<Json<Value>> {
    user.require(Role::Operator)?;
    let (current, next) = rendered(&app).await?;
    let diff = crate::diff::unified(&current.content, &next, "aktiv", "mit Routen");
    Ok(Json(json!({
        "base_sha256": current.sha256,
        "caddyfile": next,
        "diff": diff,
        "changed": current.content != next,
    })))
}

#[derive(Deserialize)]
pub struct ApplyRoutes {
    base_sha256: String,
    #[serde(default)]
    comment: String,
}

pub async fn apply_routes(
    State(app): State<AppState>,
    user: CurrentUser,
    ApiJson(req): ApiJson<ApplyRoutes>,
) -> ApiResult<Json<Value>> {
    user.require(Role::Admin)?;
    ensure_writable(&app)?;
    let (current, next) = rendered(&app).await?;
    let base = Sha256Hex::parse(req.base_sha256)?;
    if base != current.sha256 {
        return Err(ApiError::Conflict(
            "Die Caddyfile wurde inzwischen geändert. Sieh dir die Vorschau erneut an.".into(),
        ));
    }
    let comment = if req.comment.trim().is_empty() {
        "Routen angewendet".to_string()
    } else {
        req.comment
    };
    let r = do_apply(&app, &user, next, Some(base), "routes", comment, None).await?;
    Ok(Json(r))
}

/// Vorschläge für Upstreams aus veröffentlichten Container-Ports.
pub async fn suggestions(State(app): State<AppState>, _u: CurrentUser) -> ApiResult<Json<Value>> {
    let mut out = Vec::new();
    if let Some(p) = &app.podman {
        for c in p.snapshot().await.containers {
            for port in &c.ports {
                let (Some(hp), true) = (port.host_port, port.protocol == "tcp") else {
                    continue;
                };
                let host = match port.host_ip.as_deref() {
                    None | Some("0.0.0.0") | Some("::") | Some("") => "127.0.0.1".to_string(),
                    Some(ip) if ip.contains(':') => format!("[{ip}]"),
                    Some(ip) => ip.to_string(),
                };
                out.push(json!({
                    "container": c.name,
                    "state": c.state,
                    "image": c.image,
                    "container_port": port.container_port,
                    "upstream": format!("{host}:{hp}"),
                }));
            }
        }
    }
    let used: Vec<String> = sqlx::query_scalar("SELECT upstream FROM proxy_routes")
        .fetch_all(&app.db)
        .await?;
    for s in &mut out {
        let up = s["upstream"].as_str().unwrap_or_default().to_string();
        s["already_routed"] = json!(used.iter().any(|u| u.split_whitespace().any(|t| t == up)));
    }
    Ok(Json(Value::Array(out)))
}
