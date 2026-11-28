//! Audit-Log lesen und prüfen.

use axum::Json;
use axum::extract::State;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::audit::{AuditRow, VerifyReport};
use crate::auth::{CurrentUser, Role};
use crate::error::{ApiError, ApiQuery, ApiResult};
use crate::state::AppState;

use super::Page;

#[derive(Deserialize)]
pub struct AuditFilter {
    limit: Option<i64>,
    before_id: Option<i64>,
    /// Präfix der Aktion, z. B. `caddy.` oder `auth.login`.
    action: Option<String>,
    actor: Option<String>,
    target_type: Option<String>,
    target_id: Option<String>,
    outcome: Option<String>,
    since: Option<String>,
    until: Option<String>,
}

pub async fn list(
    State(app): State<AppState>,
    user: CurrentUser,
    ApiQuery(f): ApiQuery<AuditFilter>,
) -> ApiResult<Json<Value>> {
    user.require(Role::Operator)?;
    let page = Page {
        limit: f.limit,
        before_id: f.before_id,
    };
    let action_prefix = f.action.as_ref().map(|a| format!("{a}%"));
    let rows: Vec<AuditRow> = sqlx::query_as(
        "SELECT * FROM audit_log
         WHERE id < ?
           AND (? IS NULL OR action LIKE ?)
           AND (? IS NULL OR actor_name = ?)
           AND (? IS NULL OR target_type = ?)
           AND (? IS NULL OR target_id = ?)
           AND (? IS NULL OR outcome = ?)
           AND (? IS NULL OR occurred_at >= ?)
           AND (? IS NULL OR occurred_at < ?)
         ORDER BY id DESC LIMIT ?",
    )
    .bind(page.before())
    .bind(&action_prefix)
    .bind(&action_prefix)
    .bind(&f.actor)
    .bind(&f.actor)
    .bind(&f.target_type)
    .bind(&f.target_type)
    .bind(&f.target_id)
    .bind(&f.target_id)
    .bind(&f.outcome)
    .bind(&f.outcome)
    .bind(&f.since)
    .bind(&f.since)
    .bind(&f.until)
    .bind(&f.until)
    .bind(page.limit(100, 500))
    .fetch_all(&app.db)
    .await?;
    let items: Vec<Value> = rows
        .into_iter()
        .map(|r| {
            let mut v = serde_json::to_value(&r).unwrap_or(json!({}));
            v["metadata"] = serde_json::from_str(&r.metadata).unwrap_or(json!({}));
            v
        })
        .collect();
    Ok(Json(Value::Array(items)))
}

pub async fn verify(
    State(app): State<AppState>,
    user: CurrentUser,
) -> ApiResult<Json<VerifyReport>> {
    user.require(Role::Admin)?;
    app.audit.verify().await.map(Json).map_err(ApiError::from)
}
