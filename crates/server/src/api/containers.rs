//! Container-Inspector: Liste, Details, Logs, Aktionen.

use std::convert::Infallible;
use std::time::Duration;

use axum::Json;
use axum::extract::State;
use axum::response::sse::{Event, KeepAlive, Sse};
use futures::{Stream, StreamExt};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::audit::Entry;
use crate::auth::{CurrentUser, Role};
use crate::error::{ApiError, ApiPath, ApiQuery, ApiResult};
use crate::podman::{ContainerInfo, Podman};
use crate::state::{AppState, LiveEvent};

use super::ensure_writable;

fn podman(app: &AppState) -> ApiResult<&Podman> {
    app.podman.as_ref().ok_or_else(|| {
        ApiError::Unavailable("the container module is disabled (no OPSPULSE_PODMAN_SOCKET)".into())
    })
}

async fn find(app: &AppState, id: &str) -> ApiResult<ContainerInfo> {
    podman(app)?.find(id).await.ok_or(ApiError::NotFound)
}

pub async fn list(State(app): State<AppState>, _u: CurrentUser) -> ApiResult<Json<Value>> {
    let snap = podman(&app)?.snapshot().await;
    Ok(Json(
        serde_json::to_value(snap).map_err(|e| ApiError::Internal(e.into()))?,
    ))
}

pub async fn detail(
    State(app): State<AppState>,
    _u: CurrentUser,
    ApiPath(id): ApiPath<String>,
) -> ApiResult<Json<Value>> {
    let c = find(&app, &id).await?;
    let history: Vec<(String, String, Option<String>, i64, Option<i64>)> = sqlx::query_as(
        "SELECT observed_at, state, health, restart_count, exit_code FROM container_observations
         WHERE name = ? ORDER BY observed_at DESC LIMIT 50",
    )
    .bind(&c.name)
    .fetch_all(&app.db)
    .await?;
    let history: Vec<Value> = history
        .into_iter()
        .map(|(t, s, h, r, e)| json!({ "observed_at": t, "state": s, "health": h, "restart_count": r, "exit_code": e }))
        .collect();
    let mut v = serde_json::to_value(&c).map_err(|e| ApiError::Internal(e.into()))?;
    v["history"] = Value::Array(history);
    Ok(Json(v))
}

#[derive(Deserialize)]
pub struct LogsQuery {
    tail: Option<u32>,
}

/// Letzte Logzeilen ohne Folgen.
pub async fn logs(
    State(app): State<AppState>,
    _u: CurrentUser,
    ApiPath(id): ApiPath<String>,
    ApiQuery(q): ApiQuery<LogsQuery>,
) -> ApiResult<Json<Value>> {
    let c = find(&app, &id).await?;
    let tail = q.tail.unwrap_or(500).clamp(1, 10_000);
    let lines: Vec<_> = podman(&app)?
        .logs(&c.id, tail, false)
        .take(tail as usize)
        .collect()
        .await;
    let mut out = Vec::with_capacity(lines.len());
    for l in lines {
        match l {
            Ok(line) => out.push(line),
            Err(e) => return Err(ApiError::Unavailable(format!("container logs: {e}"))),
        }
    }
    Ok(Json(json!({ "container": c.name, "lines": out })))
}

/// Live-Logs als SSE. Ereignisse: `line`, `error`, `end`.
pub async fn logs_stream(
    State(app): State<AppState>,
    _u: CurrentUser,
    ApiPath(id): ApiPath<String>,
    ApiQuery(q): ApiQuery<LogsQuery>,
) -> ApiResult<Sse<impl Stream<Item = Result<Event, Infallible>>>> {
    let c = find(&app, &id).await?;
    let tail = q.tail.unwrap_or(200).clamp(0, 5000);
    let upstream = podman(&app)?.logs(&c.id, tail, true);
    let s = async_stream::stream! {
        futures::pin_mut!(upstream);
        while let Some(item) = upstream.next().await {
            match item {
                Ok(line) => {
                    if let Ok(ev) = Event::default().event("line").json_data(&line) {
                        yield Ok(ev);
                    }
                }
                Err(e) => {
                    yield Ok(Event::default().event("error").data(e.to_string()));
                    break;
                }
            }
        }
        yield Ok(Event::default().event("end").data("{}"));
    };
    Ok(Sse::new(s).keep_alive(KeepAlive::new().interval(Duration::from_secs(15))))
}

pub async fn action(
    State(app): State<AppState>,
    user: CurrentUser,
    ApiPath((id, action)): ApiPath<(String, String)>,
) -> ApiResult<Json<Value>> {
    user.require(Role::Operator)?;
    ensure_writable(&app)?;
    let c = find(&app, &id).await?;
    let p = podman(&app)?;
    let entry = Entry::new(format!("container.{action}"))
        .target("container", &c.name)
        .meta(json!({ "id": c.id, "image": c.image }));
    let result = match action.as_str() {
        "start" => p.start(&c.id).await,
        "stop" => p.stop(&c.id).await,
        "restart" => p.restart(&c.id).await,
        other => return Err(ApiError::bad_request(format!("unknown action '{other}'"))),
    };
    match result {
        Ok(()) => {
            app.audit.record(&user.actor(), entry).await?;
            // Schnappschuss sofort auffrischen, damit die Oberfläche den neuen Zustand sieht.
            crate::workers::refresh_containers(&app).await;
            app.live.publish(LiveEvent::ContainersChanged);
            Ok(Json(json!({ "ok": true })))
        }
        Err(e) => {
            app.audit
                .record(
                    &user.actor(),
                    entry.failed().meta(json!({ "error": e.to_string() })),
                )
                .await?;
            Err(ApiError::Unavailable(format!(
                "container {action} failed: {e}"
            )))
        }
    }
}
