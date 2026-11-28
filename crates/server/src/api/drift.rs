//! Config-Drift: Überwachungen und Fassungen.

use axum::Json;
use axum::extract::State;
use opspulse_shared::names::AbsolutePath;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::audit::Entry;
use crate::auth::{CurrentUser, Role};
use crate::db;
use crate::error::{ApiError, ApiJson, ApiPath, ApiQuery, ApiResult};
use crate::state::AppState;

use super::Page;

#[derive(Serialize, sqlx::FromRow)]
pub struct WatchRow {
    id: i64,
    path: String,
    label: String,
    #[serde(serialize_with = "super::users::ser_bool")]
    enabled: i64,
    check_interval_seconds: i64,
    #[serde(serialize_with = "super::users::ser_bool")]
    store_content: i64,
    max_content_bytes: i64,
    baseline_sha256: Option<String>,
    baseline_set_at: Option<String>,
    baseline_set_by_user_id: Option<i64>,
    last_sha256: Option<String>,
    last_status: String,
    last_error: Option<String>,
    last_checked_at: Option<String>,
    last_changed_at: Option<String>,
    next_check_at: Option<String>,
    created_at: String,
    updated_at: String,
}

pub async fn list(State(app): State<AppState>, _u: CurrentUser) -> ApiResult<Json<Vec<WatchRow>>> {
    Ok(Json(
        sqlx::query_as("SELECT * FROM drift_watches ORDER BY path")
            .fetch_all(&app.db)
            .await?,
    ))
}

pub async fn detail(
    State(app): State<AppState>,
    _u: CurrentUser,
    ApiPath(id): ApiPath<i64>,
) -> ApiResult<Json<WatchRow>> {
    Ok(Json(
        sqlx::query_as("SELECT * FROM drift_watches WHERE id = ?")
            .bind(id)
            .fetch_optional(&app.db)
            .await?
            .ok_or(ApiError::NotFound)?,
    ))
}

#[derive(Deserialize)]
pub struct WatchInput {
    path: String,
    #[serde(default)]
    label: String,
    #[serde(default = "yes")]
    enabled: bool,
    #[serde(default = "interval")]
    check_interval_seconds: i64,
    #[serde(default = "yes")]
    store_content: bool,
    #[serde(default = "max_bytes")]
    max_content_bytes: i64,
}

fn yes() -> bool {
    true
}
fn interval() -> i64 {
    300
}
fn max_bytes() -> i64 {
    262_144
}

impl WatchInput {
    fn check(&mut self) -> ApiResult<()> {
        self.path = self.path.trim().to_string();
        AbsolutePath::parse(self.path.clone())?;
        if self.label.len() > 200 {
            return Err(ApiError::validation(
                "Die Bezeichnung hat höchstens 200 Zeichen.",
            ));
        }
        if !(30..=86_400).contains(&self.check_interval_seconds) {
            return Err(ApiError::validation(
                "Das Prüfintervall liegt zwischen 30 Sekunden und 1 Tag.",
            ));
        }
        if !(0..=1_048_576).contains(&self.max_content_bytes) {
            return Err(ApiError::validation("Höchstens 1 MiB Inhalt je Fassung."));
        }
        Ok(())
    }
}

pub async fn create(
    State(app): State<AppState>,
    user: CurrentUser,
    ApiJson(mut input): ApiJson<WatchInput>,
) -> ApiResult<Json<WatchRow>> {
    user.require(Role::Admin)?;
    input.check()?;
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO drift_watches (path, label, enabled, check_interval_seconds, store_content, max_content_bytes)
         VALUES (?, ?, ?, ?, ?, ?) RETURNING id",
    )
    .bind(&input.path)
    .bind(input.label.trim())
    .bind(input.enabled)
    .bind(input.check_interval_seconds)
    .bind(input.store_content)
    .bind(input.max_content_bytes)
    .fetch_one(&app.db)
    .await
    .map_err(|e| match &e {
        sqlx::Error::Database(d) if d.is_unique_violation() => {
            ApiError::Conflict("Diese Datei wird schon überwacht.".into())
        }
        _ => e.into(),
    })?;
    app.audit
        .record(
            &user.actor(),
            Entry::new("drift.create")
                .target("drift_watch", id)
                .meta(json!({ "path": input.path })),
        )
        .await?;
    if let Err(e) = crate::drift::check(&app, Some(id)).await {
        tracing::warn!(error = %e, "initial drift check failed");
    }
    detail(State(app), user, ApiPath(id)).await
}

pub async fn update(
    State(app): State<AppState>,
    user: CurrentUser,
    ApiPath(id): ApiPath<i64>,
    ApiJson(mut input): ApiJson<WatchInput>,
) -> ApiResult<Json<WatchRow>> {
    user.require(Role::Admin)?;
    input.check()?;
    let current: Option<String> = sqlx::query_scalar("SELECT path FROM drift_watches WHERE id = ?")
        .bind(id)
        .fetch_optional(&app.db)
        .await?;
    let current = current.ok_or(ApiError::NotFound)?;
    if current != input.path {
        return Err(ApiError::validation(
            "Der Pfad lässt sich nicht ändern. Lege für eine andere Datei eine neue Überwachung an.",
        ));
    }
    sqlx::query(
        "UPDATE drift_watches SET label = ?, enabled = ?, check_interval_seconds = ?, store_content = ?,
            max_content_bytes = ?, updated_at = ? WHERE id = ?",
    )
    .bind(input.label.trim())
    .bind(input.enabled)
    .bind(input.check_interval_seconds)
    .bind(input.store_content)
    .bind(input.max_content_bytes)
    .bind(db::now())
    .bind(id)
    .execute(&app.db)
    .await?;
    if !input.enabled {
        app.alerts.resolve(&format!("drift:{id}")).await?;
    }
    app.audit
        .record(
            &user.actor(),
            Entry::new("drift.update").target("drift_watch", id),
        )
        .await?;
    detail(State(app), user, ApiPath(id)).await
}

pub async fn remove(
    State(app): State<AppState>,
    user: CurrentUser,
    ApiPath(id): ApiPath<i64>,
) -> ApiResult<Json<Value>> {
    user.require(Role::Admin)?;
    let n = sqlx::query("DELETE FROM drift_watches WHERE id = ?")
        .bind(id)
        .execute(&app.db)
        .await?
        .rows_affected();
    if n == 0 {
        return Err(ApiError::NotFound);
    }
    app.alerts.resolve(&format!("drift:{id}")).await?;
    app.audit
        .record(
            &user.actor(),
            Entry::new("drift.delete").target("drift_watch", id),
        )
        .await?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Serialize, sqlx::FromRow)]
pub struct RevisionSummary {
    id: i64,
    previous_revision_id: Option<i64>,
    observed_at: String,
    sha256: Option<String>,
    size_bytes: Option<i64>,
    mode: Option<i64>,
    uid: Option<i64>,
    gid: Option<i64>,
    selinux_context: Option<String>,
    content_state: String,
    #[sqlx(default)]
    is_baseline: bool,
}

pub async fn revisions(
    State(app): State<AppState>,
    _u: CurrentUser,
    ApiPath(id): ApiPath<i64>,
    ApiQuery(p): ApiQuery<Page>,
) -> ApiResult<Json<Vec<RevisionSummary>>> {
    let baseline: Option<Option<String>> =
        sqlx::query_scalar("SELECT baseline_sha256 FROM drift_watches WHERE id = ?")
            .bind(id)
            .fetch_optional(&app.db)
            .await?;
    let baseline = baseline.ok_or(ApiError::NotFound)?;
    let mut rows: Vec<RevisionSummary> = sqlx::query_as(
        "SELECT id, previous_revision_id, observed_at, sha256, size_bytes, mode, uid, gid, selinux_context, content_state
         FROM drift_revisions WHERE watch_id = ? AND id < ? ORDER BY id DESC LIMIT ?",
    )
    .bind(id)
    .bind(p.before())
    .bind(p.limit(50, 500))
    .fetch_all(&app.db)
    .await?;
    for r in &mut rows {
        r.is_baseline = r.sha256.is_some() && r.sha256 == baseline;
    }
    Ok(Json(rows))
}

pub async fn revision(
    State(app): State<AppState>,
    _u: CurrentUser,
    ApiPath((id, rev)): ApiPath<(i64, i64)>,
) -> ApiResult<Json<Value>> {
    let row: Option<(String, Option<String>, Option<String>, String, Option<String>)> = sqlx::query_as(
        "SELECT observed_at, sha256, content, content_state, diff_from_previous FROM drift_revisions
         WHERE id = ? AND watch_id = ?",
    )
    .bind(rev)
    .bind(id)
    .fetch_optional(&app.db)
    .await?;
    let (observed_at, sha, content, state, diff) = row.ok_or(ApiError::NotFound)?;
    Ok(Json(json!({
        "id": rev,
        "observed_at": observed_at,
        "sha256": sha,
        "content_state": state,
        "content": content,
        "diff_from_previous": diff,
    })))
}

/// Aktuellen Stand als neue Baseline bestätigen.
pub async fn accept_baseline(
    State(app): State<AppState>,
    user: CurrentUser,
    ApiPath(id): ApiPath<i64>,
) -> ApiResult<Json<Value>> {
    user.require(Role::Operator)?;
    let row: Option<(Option<String>, Option<String>)> =
        sqlx::query_as("SELECT baseline_sha256, last_sha256 FROM drift_watches WHERE id = ?")
            .bind(id)
            .fetch_optional(&app.db)
            .await?;
    let (before, current) = row.ok_or(ApiError::NotFound)?;
    let current =
        current.ok_or_else(|| ApiError::Conflict("Es gibt noch keinen gelesenen Stand.".into()))?;
    sqlx::query(
        "UPDATE drift_watches SET baseline_sha256 = ?, baseline_set_at = ?, baseline_set_by_user_id = ?,
            last_status = 'in_sync' WHERE id = ?",
    )
    .bind(&current)
    .bind(db::now())
    .bind(user.id)
    .bind(id)
    .execute(&app.db)
    .await?;
    app.alerts.resolve(&format!("drift:{id}")).await?;
    app.audit
        .record(
            &user.actor(),
            Entry::new("drift.baseline_accept")
                .target("drift_watch", id)
                .meta(json!({ "from": before, "to": current })),
        )
        .await?;
    Ok(Json(json!({ "ok": true, "baseline_sha256": current })))
}

pub async fn check_now(
    State(app): State<AppState>,
    user: CurrentUser,
    ApiPath(id): ApiPath<i64>,
) -> ApiResult<Json<WatchRow>> {
    user.require(Role::Operator)?;
    crate::drift::check(&app, Some(id))
        .await
        .map_err(|e| match e {
            crate::drift::DriftError::Db(d) => ApiError::Database(d),
            crate::drift::DriftError::Agent(a) => ApiError::Agent(a),
        })?;
    detail(State(app), user, ApiPath(id)).await
}
