//! Alerts und Benachrichtigungsregeln.

use axum::Json;
use axum::extract::State;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::alerts::{AlertRow, Severity};
use crate::audit::Entry;
use crate::auth::{CurrentUser, Role};
use crate::db;
use crate::error::{ApiError, ApiJson, ApiPath, ApiQuery, ApiResult};
use crate::state::AppState;

use super::Page;

#[derive(Deserialize)]
pub struct AlertFilter {
    /// `firing` (Standard), `resolved` oder `all`.
    state: Option<String>,
    source_type: Option<String>,
    limit: Option<i64>,
    before_id: Option<i64>,
}

fn alert_json(a: &AlertRow) -> Value {
    let mut v = serde_json::to_value(a).unwrap_or(json!({}));
    v["labels"] = serde_json::from_str(&a.labels).unwrap_or(json!({}));
    v
}

pub async fn list(
    State(app): State<AppState>,
    _u: CurrentUser,
    ApiQuery(f): ApiQuery<AlertFilter>,
) -> ApiResult<Json<Value>> {
    let state = f.state.as_deref().unwrap_or("firing");
    if !matches!(state, "firing" | "resolved" | "all") {
        return Err(ApiError::bad_request(
            "state must be firing, resolved or all",
        ));
    }
    let page = Page {
        limit: f.limit,
        before_id: f.before_id,
    };
    let rows: Vec<AlertRow> = sqlx::query_as(
        "SELECT * FROM alerts WHERE id < ? AND (? = 'all' OR state = ?) AND (? IS NULL OR source_type = ?)
         ORDER BY CASE WHEN state = 'firing' THEN 0 ELSE 1 END,
                  CASE severity WHEN 'critical' THEN 0 WHEN 'warning' THEN 1 ELSE 2 END, id DESC LIMIT ?",
    )
    .bind(page.before())
    .bind(state)
    .bind(state)
    .bind(&f.source_type)
    .bind(&f.source_type)
    .bind(page.limit(100, 500))
    .fetch_all(&app.db)
    .await?;
    Ok(Json(Value::Array(rows.iter().map(alert_json).collect())))
}

pub async fn detail(
    State(app): State<AppState>,
    _u: CurrentUser,
    ApiPath(id): ApiPath<i64>,
) -> ApiResult<Json<Value>> {
    let a: AlertRow = sqlx::query_as("SELECT * FROM alerts WHERE id = ?")
        .bind(id)
        .fetch_optional(&app.db)
        .await?
        .ok_or(ApiError::NotFound)?;
    Ok(Json(alert_json(&a)))
}

pub async fn acknowledge(
    State(app): State<AppState>,
    user: CurrentUser,
    ApiPath(id): ApiPath<i64>,
) -> ApiResult<Json<Value>> {
    user.require(Role::Operator)?;
    let n = sqlx::query(
        "UPDATE alerts SET acknowledged_at = ?, acknowledged_by_user_id = ? WHERE id = ? AND state = 'firing'
            AND acknowledged_at IS NULL",
    )
    .bind(db::now())
    .bind(user.id)
    .bind(id)
    .execute(&app.db)
    .await?
    .rows_affected();
    if n == 0 {
        return Err(ApiError::Conflict(
            "Der Alert ist nicht offen oder schon quittiert.".into(),
        ));
    }
    app.audit
        .record(
            &user.actor(),
            Entry::new("alert.acknowledge").target("alert", id),
        )
        .await?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Serialize, sqlx::FromRow)]
pub struct RuleRow {
    id: i64,
    name: String,
    source_type: Option<String>,
    min_severity: String,
    target_id: i64,
    target_name: String,
    #[serde(serialize_with = "super::users::ser_bool")]
    notify_on_resolve: i64,
    repeat_every_seconds: Option<i64>,
    #[serde(serialize_with = "super::users::ser_bool")]
    enabled: i64,
    created_at: String,
}

pub async fn list_rules(
    State(app): State<AppState>,
    user: CurrentUser,
) -> ApiResult<Json<Vec<RuleRow>>> {
    user.require(Role::Operator)?;
    Ok(Json(
        sqlx::query_as(
            "SELECT r.id, r.name, r.source_type, r.min_severity, r.target_id, t.name AS target_name,
                    r.notify_on_resolve, r.repeat_every_seconds, r.enabled, r.created_at
             FROM alert_rules r JOIN notification_targets t ON t.id = r.target_id ORDER BY r.name",
        )
        .fetch_all(&app.db)
        .await?,
    ))
}

const SOURCE_TYPES: [&str; 9] = [
    "heartbeat",
    "tls",
    "drift",
    "container",
    "unit",
    "updates",
    "reboot",
    "agent",
    "disk",
];

#[derive(Deserialize)]
pub struct RuleInput {
    name: String,
    source_type: Option<String>,
    min_severity: Severity,
    target_id: i64,
    #[serde(default = "yes")]
    notify_on_resolve: bool,
    repeat_every_seconds: Option<i64>,
    #[serde(default = "yes")]
    enabled: bool,
}

fn yes() -> bool {
    true
}

impl RuleInput {
    fn check(&self) -> ApiResult<()> {
        if self.name.trim().is_empty() || self.name.len() > 100 {
            return Err(ApiError::validation("Der Name braucht 1 bis 100 Zeichen."));
        }
        if let Some(s) = &self.source_type {
            if !SOURCE_TYPES.contains(&s.as_str()) {
                return Err(ApiError::validation("Unbekannte Quelle."));
            }
        }
        if self.repeat_every_seconds.is_some_and(|r| r < 300) {
            return Err(ApiError::validation(
                "Erinnerungen frühestens alle 5 Minuten.",
            ));
        }
        Ok(())
    }
}

impl<'de> Deserialize<'de> for Severity {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        Severity::parse(&s)
            .ok_or_else(|| serde::de::Error::custom("severity must be info, warning or critical"))
    }
}

fn fk(e: sqlx::Error) -> ApiError {
    match &e {
        sqlx::Error::Database(d) if d.is_foreign_key_violation() => {
            ApiError::validation("Das Ziel existiert nicht.")
        }
        _ => e.into(),
    }
}

pub async fn create_rule(
    State(app): State<AppState>,
    user: CurrentUser,
    ApiJson(input): ApiJson<RuleInput>,
) -> ApiResult<Json<Value>> {
    user.require(Role::Admin)?;
    input.check()?;
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO alert_rules (name, source_type, min_severity, target_id, notify_on_resolve, repeat_every_seconds, enabled)
         VALUES (?, ?, ?, ?, ?, ?, ?) RETURNING id",
    )
    .bind(input.name.trim())
    .bind(&input.source_type)
    .bind(input.min_severity.as_str())
    .bind(input.target_id)
    .bind(input.notify_on_resolve)
    .bind(input.repeat_every_seconds)
    .bind(input.enabled)
    .fetch_one(&app.db)
    .await
    .map_err(fk)?;
    app.audit
        .record(
            &user.actor(),
            Entry::new("alert_rule.create").target("alert_rule", id),
        )
        .await?;
    Ok(Json(json!({ "id": id })))
}

pub async fn update_rule(
    State(app): State<AppState>,
    user: CurrentUser,
    ApiPath(id): ApiPath<i64>,
    ApiJson(input): ApiJson<RuleInput>,
) -> ApiResult<Json<Value>> {
    user.require(Role::Admin)?;
    input.check()?;
    let n = sqlx::query(
        "UPDATE alert_rules SET name = ?, source_type = ?, min_severity = ?, target_id = ?, notify_on_resolve = ?,
            repeat_every_seconds = ?, enabled = ? WHERE id = ?",
    )
    .bind(input.name.trim())
    .bind(&input.source_type)
    .bind(input.min_severity.as_str())
    .bind(input.target_id)
    .bind(input.notify_on_resolve)
    .bind(input.repeat_every_seconds)
    .bind(input.enabled)
    .bind(id)
    .execute(&app.db)
    .await
    .map_err(fk)?
    .rows_affected();
    if n == 0 {
        return Err(ApiError::NotFound);
    }
    app.audit
        .record(
            &user.actor(),
            Entry::new("alert_rule.update").target("alert_rule", id),
        )
        .await?;
    Ok(Json(json!({ "ok": true })))
}

pub async fn delete_rule(
    State(app): State<AppState>,
    user: CurrentUser,
    ApiPath(id): ApiPath<i64>,
) -> ApiResult<Json<Value>> {
    user.require(Role::Admin)?;
    let n = sqlx::query("DELETE FROM alert_rules WHERE id = ?")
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
            Entry::new("alert_rule.delete").target("alert_rule", id),
        )
        .await?;
    Ok(Json(json!({ "ok": true })))
}
