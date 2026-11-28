//! Host-Daten über den Agent.

use axum::Json;
use axum::extract::State;
use chrono::Utc;
use opspulse_shared::{AgentRequest, AgentResponse};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::audit::Entry;
use crate::auth::{CurrentUser, Role};
use crate::db;
use crate::error::{ApiError, ApiQuery, ApiResult};
use crate::state::AppState;

/// Ruft den Agent auf und gibt die Nutzdaten der Antwort als JSON zurück.
pub(super) async fn passthrough(app: &AppState, req: AgentRequest) -> ApiResult<Json<Value>> {
    let resp = app.agent.call(req).await?;
    Ok(Json(response_data(resp)?))
}

pub(super) fn response_data(resp: AgentResponse) -> ApiResult<Value> {
    let v = serde_json::to_value(&resp).map_err(|e| ApiError::Internal(e.into()))?;
    Ok(v.get("data").cloned().unwrap_or(Value::Null))
}

pub async fn info(State(app): State<AppState>, _u: CurrentUser) -> ApiResult<Json<Value>> {
    passthrough(&app, AgentRequest::HostInfo).await
}

pub async fn metrics(State(app): State<AppState>, _u: CurrentUser) -> ApiResult<Json<Value>> {
    if let Some(m) = app.cache.metrics.read().await.clone() {
        let fresh = Utc::now() - m.collected_at < chrono::Duration::seconds(10);
        if fresh {
            return Ok(Json(
                serde_json::to_value(m).map_err(|e| ApiError::Internal(e.into()))?,
            ));
        }
    }
    let m = app.agent.host_metrics().await?;
    *app.cache.metrics.write().await = Some(m.clone());
    Ok(Json(
        serde_json::to_value(m).map_err(|e| ApiError::Internal(e.into()))?,
    ))
}

#[derive(Deserialize)]
pub struct HistoryQuery {
    /// Zeitraum in Stunden (Standard 24, höchstens 24·30).
    hours: Option<i64>,
}

pub async fn metrics_history(
    State(app): State<AppState>,
    _u: CurrentUser,
    ApiQuery(q): ApiQuery<HistoryQuery>,
) -> ApiResult<Json<Value>> {
    let hours = q.hours.unwrap_or(24).clamp(1, 24 * 30);
    let since = db::ts(Utc::now() - chrono::Duration::hours(hours));
    // Für lange Zeiträume verdichten: höchstens ~720 Punkte.
    let bucket_secs = (hours * 3600 / 720).max(60);
    let rows: Vec<(String, f64, f64, i64, i64, i64, i64)> = sqlx::query_as(
        "SELECT MIN(sampled_at), AVG(cpu_percent), AVG(load_1), CAST(AVG(memory_used_bytes) AS INTEGER),
                MAX(memory_total_bytes), CAST(AVG(swap_used_bytes) AS INTEGER), MAX(swap_total_bytes)
         FROM metric_samples WHERE sampled_at >= ?
         GROUP BY CAST(strftime('%s', sampled_at) AS INTEGER) / ?
         ORDER BY 1",
    )
    .bind(&since)
    .bind(bucket_secs)
    .fetch_all(&app.db)
    .await?;
    let points: Vec<Value> = rows
        .into_iter()
        .map(|(t, cpu, load, mu, mt, su, st)| {
            json!({ "t": t, "cpu": (cpu * 10.0).round() / 10.0, "load1": (load * 100.0).round() / 100.0,
                    "mem_used": mu, "mem_total": mt, "swap_used": su, "swap_total": st })
        })
        .collect();
    Ok(Json(
        json!({ "hours": hours, "bucket_seconds": bucket_secs, "points": points }),
    ))
}

pub async fn ports(State(app): State<AppState>, _u: CurrentUser) -> ApiResult<Json<Value>> {
    passthrough(&app, AgentRequest::ListeningPorts).await
}

/// Letzter gespeicherter Update-Bericht (ohne den Host neu zu befragen).
pub async fn updates(State(app): State<AppState>, _u: CurrentUser) -> ApiResult<Json<Value>> {
    let row: Option<String> =
        sqlx::query_scalar("SELECT report FROM update_reports ORDER BY checked_at DESC LIMIT 1")
            .fetch_optional(&app.db)
            .await?;
    Ok(Json(match row {
        Some(r) => serde_json::from_str(&r).unwrap_or(Value::Null),
        None => Value::Null,
    }))
}

#[derive(Deserialize, Default)]
pub struct CheckUpdates {
    #[serde(default)]
    refresh_metadata: bool,
}

/// Neue Prüfung auslösen und speichern.
pub async fn check_updates(
    State(app): State<AppState>,
    user: CurrentUser,
    body: Option<axum::Json<CheckUpdates>>,
) -> ApiResult<Json<Value>> {
    user.require(Role::Operator)?;
    let refresh = body.map(|b| b.refresh_metadata).unwrap_or(false);
    let report = crate::workers::run_update_check(&app, refresh).await?;
    app.audit
        .record(
            &user.actor(),
            Entry::new("host.update_check").meta(json!({ "refresh_metadata": refresh })),
        )
        .await?;
    Ok(Json(
        serde_json::to_value(report).map_err(|e| ApiError::Internal(e.into()))?,
    ))
}

pub async fn reboot(State(app): State<AppState>, _u: CurrentUser) -> ApiResult<Json<Value>> {
    passthrough(&app, AgentRequest::RebootStatus).await
}

pub async fn firewall(State(app): State<AppState>, _u: CurrentUser) -> ApiResult<Json<Value>> {
    passthrough(&app, AgentRequest::FirewallStatus).await
}

pub async fn selinux(State(app): State<AppState>, _u: CurrentUser) -> ApiResult<Json<Value>> {
    passthrough(&app, AgentRequest::SelinuxStatus).await
}

pub async fn sessions(State(app): State<AppState>, _u: CurrentUser) -> ApiResult<Json<Value>> {
    passthrough(&app, AgentRequest::ActiveSessions).await
}

#[derive(Deserialize)]
pub struct FailedLoginsQuery {
    hours: Option<i64>,
    limit: Option<u32>,
}

pub async fn failed_logins(
    State(app): State<AppState>,
    _u: CurrentUser,
    ApiQuery(q): ApiQuery<FailedLoginsQuery>,
) -> ApiResult<Json<Value>> {
    let hours = q.hours.unwrap_or(24).clamp(1, 24 * 30);
    let since = Utc::now() - chrono::Duration::hours(hours);
    passthrough(
        &app,
        AgentRequest::FailedLogins {
            since,
            limit: q.limit.unwrap_or(500).clamp(1, 5000),
        },
    )
    .await
}
