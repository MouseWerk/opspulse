//! Quadlet-Dateien lesen und bearbeiten.

use axum::Json;
use axum::extract::State;
use opspulse_shared::model::quadlet::MAX_QUADLET_BYTES;
use opspulse_shared::names::{QuadletFileName, Sha256Hex};
use opspulse_shared::{AgentRequest, AgentResponse};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::audit::Entry;
use crate::auth::{CurrentUser, Role};
use crate::error::{ApiError, ApiJson, ApiPath, ApiQuery, ApiResult};
use crate::state::AppState;

use super::ensure_writable;
use super::host::{passthrough, response_data};
use super::systemd::{ScopeQuery, scope_from, scope_label};

pub async fn list(
    State(app): State<AppState>,
    _u: CurrentUser,
    ApiQuery(q): ApiQuery<ScopeQuery>,
) -> ApiResult<Json<Value>> {
    let scope = scope_from(q_user(&q))?;
    passthrough(&app, AgentRequest::ListQuadlets { scope }).await
}

fn q_user(q: &ScopeQuery) -> Option<&str> {
    q.user()
}

pub async fn read(
    State(app): State<AppState>,
    _u: CurrentUser,
    ApiPath(name): ApiPath<String>,
    ApiQuery(q): ApiQuery<ScopeQuery>,
) -> ApiResult<Json<Value>> {
    let scope = scope_from(q_user(&q))?;
    let name = QuadletFileName::parse(name)?;
    passthrough(&app, AgentRequest::ReadQuadlet { scope, name }).await
}

#[derive(Deserialize)]
pub struct WriteQuadlet {
    content: String,
    /// Hash der Fassung, die bearbeitet wurde. Fehlt er, wird neu angelegt.
    expected_sha256: Option<String>,
    #[serde(default = "yes")]
    daemon_reload: bool,
}

fn yes() -> bool {
    true
}

async fn current_content(app: &AppState, req: AgentRequest) -> Option<String> {
    match app.agent.call(req).await {
        Ok(AgentResponse::Quadlet(q)) => Some(q.content),
        _ => None,
    }
}

pub async fn write(
    State(app): State<AppState>,
    user: CurrentUser,
    ApiPath(name): ApiPath<String>,
    ApiQuery(q): ApiQuery<ScopeQuery>,
    ApiJson(req): ApiJson<WriteQuadlet>,
) -> ApiResult<Json<Value>> {
    user.require(Role::Admin)?;
    ensure_writable(&app)?;
    if req.content.len() > MAX_QUADLET_BYTES {
        return Err(ApiError::PayloadTooLarge);
    }
    let scope = scope_from(q_user(&q))?;
    let name = QuadletFileName::parse(name)?;
    let expected = req.expected_sha256.map(Sha256Hex::parse).transpose()?;
    let before = if expected.is_some() {
        current_content(
            &app,
            AgentRequest::ReadQuadlet {
                scope: scope.clone(),
                name: name.clone(),
            },
        )
        .await
    } else {
        None
    };
    let entry_base =
        Entry::new("quadlet.write").target("quadlet", format!("{}/{name}", scope_label(&scope)));
    let result = app
        .agent
        .call(AgentRequest::WriteQuadlet {
            scope,
            name,
            content: req.content.clone(),
            expected_sha256: expected,
            daemon_reload: req.daemon_reload,
        })
        .await;
    match result {
        Ok(resp) => {
            app.audit
                .record(&user.actor(), entry_base.change(before, Some(req.content)))
                .await?;
            Ok(Json(response_data(resp)?))
        }
        Err(e) => {
            app.audit
                .record(
                    &user.actor(),
                    entry_base.failed().meta(json!({ "error": e.to_string() })),
                )
                .await?;
            Err(e.into())
        }
    }
}

#[derive(Deserialize)]
pub struct DeleteQuery {
    user: Option<String>,
    expected_sha256: String,
    #[serde(default = "yes")]
    daemon_reload: bool,
}

pub async fn remove(
    State(app): State<AppState>,
    user: CurrentUser,
    ApiPath(name): ApiPath<String>,
    ApiQuery(q): ApiQuery<DeleteQuery>,
) -> ApiResult<Json<Value>> {
    user.require(Role::Admin)?;
    ensure_writable(&app)?;
    let scope = scope_from(q.user.as_deref())?;
    let name = QuadletFileName::parse(name)?;
    let expected = Sha256Hex::parse(q.expected_sha256)?;
    let before = current_content(
        &app,
        AgentRequest::ReadQuadlet {
            scope: scope.clone(),
            name: name.clone(),
        },
    )
    .await;
    let entry =
        Entry::new("quadlet.delete").target("quadlet", format!("{}/{name}", scope_label(&scope)));
    match app
        .agent
        .call(AgentRequest::DeleteQuadlet {
            scope,
            name,
            expected_sha256: expected,
            daemon_reload: q.daemon_reload,
        })
        .await
    {
        Ok(_) => {
            app.audit
                .record(&user.actor(), entry.change(before, None))
                .await?;
            Ok(Json(json!({ "ok": true })))
        }
        Err(e) => {
            app.audit
                .record(
                    &user.actor(),
                    entry.failed().meta(json!({ "error": e.to_string() })),
                )
                .await?;
            Err(e.into())
        }
    }
}
