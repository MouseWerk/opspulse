//! Systemstatus, Übersicht, Einstellungen.

use std::sync::atomic::Ordering;

use axum::Json;
use axum::extract::State;
use serde_json::{Value, json};

use crate::audit::Entry;
use crate::auth::{CurrentUser, Role};
use crate::error::{ApiError, ApiJson, ApiResult};
use crate::settings::Settings;
use crate::state::AppState;

/// Was die Oberfläche beim Start wissen muss: Version, Nur-lesen, Agent, Podman.
pub async fn status(State(app): State<AppState>, _user: CurrentUser) -> ApiResult<Json<Value>> {
    let info = app.cache.info.read().await.clone();
    let agent_error = app.cache.agent_error.read().await.clone();
    let podman = match &app.podman {
        Some(p) => {
            let s = p.snapshot().await;
            json!({ "enabled": true, "reachable": s.reachable, "error": s.error, "engine": s.engine, "version": s.version })
        }
        None => json!({ "enabled": false, "reachable": false }),
    };
    Ok(Json(json!({
        "version": env!("CARGO_PKG_VERSION"),
        "protocol_version": opspulse_shared::PROTOCOL_VERSION,
        "read_only": app.cfg.read_only,
        "started_at": crate::db::ts(app.started_at),
        "agent": {
            "reachable": app.cache.agent_reachable.load(Ordering::Relaxed),
            "error": agent_error,
            "host": info,
        },
        "podman": podman,
    })))
}

/// Alles für das Dashboard in einer Antwort.
pub async fn overview(State(app): State<AppState>, _user: CurrentUser) -> ApiResult<Json<Value>> {
    let db = &app.db;
    let counts = |sql: &'static str| async move {
        let rows: Vec<(String, i64)> = sqlx::query_as(sql).fetch_all(db).await?;
        Ok::<Value, sqlx::Error>(Value::Object(
            rows.into_iter().map(|(k, v)| (k, json!(v))).collect(),
        ))
    };
    let heartbeats = counts("SELECT status, COUNT(*) FROM heartbeats GROUP BY status").await?;
    let tls = counts(
        "SELECT last_status, COUNT(*) FROM tls_endpoints WHERE enabled = 1 GROUP BY last_status",
    )
    .await?;
    let drift = counts(
        "SELECT last_status, COUNT(*) FROM drift_watches WHERE enabled = 1 GROUP BY last_status",
    )
    .await?;
    let alerts_by_sev =
        counts("SELECT severity, COUNT(*) FROM alerts WHERE state = 'firing' GROUP BY severity")
            .await?;

    let recent_alerts: Vec<crate::alerts::AlertRow> = sqlx::query_as(
        "SELECT * FROM alerts WHERE state = 'firing'
         ORDER BY CASE severity WHEN 'critical' THEN 0 WHEN 'warning' THEN 1 ELSE 2 END, last_fired_at DESC LIMIT 10",
    )
    .fetch_all(db)
    .await?;

    let update: Option<(String, String, i64, i64, i64)> = sqlx::query_as(
        "SELECT checked_at, manager, pending_count, security_count, reboot_required
         FROM update_reports ORDER BY checked_at DESC LIMIT 1",
    )
    .fetch_optional(db)
    .await?;

    let next_tls: Vec<(i64, String, String, i64, Option<String>, String)> = sqlx::query_as(
        "SELECT id, name, host, port, last_not_after, last_status FROM tls_endpoints
         WHERE enabled = 1 AND last_not_after IS NOT NULL ORDER BY last_not_after LIMIT 5",
    )
    .fetch_all(db)
    .await?;

    let caddy: Option<(Option<i64>, Option<String>)> =
        sqlx::query_as("SELECT active_snapshot_id, last_synced_at FROM caddy_state WHERE id = 1")
            .fetch_optional(db)
            .await?;

    let containers = match &app.podman {
        Some(p) => {
            let s = p.snapshot().await;
            let running = s.containers.iter().filter(|c| c.state == "running").count();
            let zombies: Vec<Value> = s
                .containers
                .iter()
                .filter(|c| c.zombie.is_some())
                .map(|c| json!({ "id": c.id, "name": c.name, "reason": c.zombie }))
                .collect();
            json!({
                "enabled": true,
                "reachable": s.reachable,
                "total": s.containers.len(),
                "running": running,
                "stopped": s.containers.len() - running,
                "zombies": zombies,
            })
        }
        None => json!({ "enabled": false }),
    };

    Ok(Json(json!({
        "host": app.cache.info.read().await.clone(),
        "metrics": app.cache.metrics.read().await.clone(),
        "agent_reachable": app.cache.agent_reachable.load(Ordering::Relaxed),
        "read_only": app.cfg.read_only,
        "containers": containers,
        "heartbeats": heartbeats,
        "tls": tls,
        "tls_next_expiries": next_tls.into_iter().map(|(id, name, host, port, not_after, status)| json!({
            "id": id, "name": name, "host": host, "port": port, "not_after": not_after, "status": status
        })).collect::<Vec<_>>(),
        "drift": drift,
        "alerts": { "by_severity": alerts_by_sev, "firing": recent_alerts },
        "updates": update.map(|(checked_at, manager, pending, security, reboot)| json!({
            "checked_at": checked_at, "manager": manager, "pending": pending,
            "security": security, "reboot_required": reboot != 0
        })),
        "caddy": caddy.map(|(active, synced)| json!({ "active_snapshot_id": active, "last_synced_at": synced })),
    })))
}

pub async fn get_settings(
    State(app): State<AppState>,
    user: CurrentUser,
) -> ApiResult<Json<Settings>> {
    user.require(Role::Viewer)?;
    Ok(Json(Settings::load(&app.db).await))
}

pub async fn put_settings(
    State(app): State<AppState>,
    user: CurrentUser,
    ApiJson(new): ApiJson<Settings>,
) -> ApiResult<Json<Settings>> {
    user.require(Role::Admin)?;
    new.validate().map_err(ApiError::validation)?;
    let before = Settings::load(&app.db).await;
    new.save(&app.db, Some(user.id)).await?;
    app.audit
        .record(
            &user.actor(),
            Entry::new("settings.update")
                .target("settings", "general")
                .change(
                    serde_json::to_string_pretty(&before).ok(),
                    serde_json::to_string_pretty(&new).ok(),
                ),
        )
        .await?;
    Ok(Json(new))
}
