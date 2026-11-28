//! Systemd-Units, angeheftete Units, Journal.

use std::convert::Infallible;
use std::time::Duration;

use axum::Json;
use axum::extract::State;
use axum::response::sse::{Event, KeepAlive, Sse};
use futures::{Stream, StreamExt};
use opspulse_shared::model::journal::{JournalQuery, SyslogPriority};
use opspulse_shared::model::systemd::{ListUnitsParams, UnitAction};
use opspulse_shared::names::{JournalCursor, LinuxUserName, Scope, UnitKind, UnitName};
use opspulse_shared::{AgentRequest, StreamItem};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::audit::Entry;
use crate::auth::{CurrentUser, Role};
use crate::db;
use crate::error::{ApiError, ApiJson, ApiPath, ApiQuery, ApiResult};
use crate::state::AppState;

use super::ensure_writable;
use super::host::passthrough;

#[derive(Debug, Deserialize, Default)]
pub struct ScopeQuery {
    /// Benutzer für rootless/User-Units; fehlt er, gilt der System-Scope.
    user: Option<String>,
}

impl ScopeQuery {
    pub fn user(&self) -> Option<&str> {
        self.user.as_deref()
    }
}

pub(super) fn scope_from(user: Option<&str>) -> ApiResult<Scope> {
    match user.map(str::trim).filter(|u| !u.is_empty()) {
        None => Ok(Scope::System),
        Some(u) => Ok(Scope::User {
            user: LinuxUserName::parse(u)?,
        }),
    }
}

pub(super) fn scope_label(scope: &Scope) -> String {
    match scope {
        Scope::System => "system".into(),
        Scope::User { user } => format!("user:{user}"),
    }
}

#[derive(Debug, Deserialize)]
pub struct ListQuery {
    user: Option<String>,
    /// Kommagetrennt, z. B. `service,timer`.
    kinds: Option<String>,
}

pub async fn list_units(
    State(app): State<AppState>,
    _u: CurrentUser,
    ApiQuery(q): ApiQuery<ListQuery>,
) -> ApiResult<Json<Value>> {
    let scope = scope_from(q.user.as_deref())?;
    let kinds = match q.kinds.as_deref() {
        None | Some("") => vec![],
        Some(k) => k
            .split(',')
            .map(|s| {
                UnitKind::from_suffix(s.trim())
                    .ok_or_else(|| ApiError::bad_request(format!("unknown unit type '{s}'")))
            })
            .collect::<ApiResult<Vec<_>>>()?,
    };
    passthrough(
        &app,
        AgentRequest::ListUnits(ListUnitsParams {
            scope,
            kinds,
            names: vec![],
        }),
    )
    .await
}

pub async fn unit_status(
    State(app): State<AppState>,
    _u: CurrentUser,
    ApiPath(name): ApiPath<String>,
    ApiQuery(q): ApiQuery<ScopeQuery>,
) -> ApiResult<Json<Value>> {
    let unit = UnitName::parse(name)?;
    let scope = scope_from(q.user.as_deref())?;
    passthrough(&app, AgentRequest::UnitStatus { scope, unit }).await
}

pub async fn unit_action(
    State(app): State<AppState>,
    user: CurrentUser,
    ApiPath((name, action)): ApiPath<(String, String)>,
    ApiQuery(q): ApiQuery<ScopeQuery>,
) -> ApiResult<Json<Value>> {
    user.require(Role::Operator)?;
    ensure_writable(&app)?;
    let unit = UnitName::parse(name)?;
    let scope = scope_from(q.user.as_deref())?;
    let action = match action.as_str() {
        "start" => UnitAction::Start,
        "stop" => UnitAction::Stop,
        "restart" => UnitAction::Restart,
        "reload" => UnitAction::Reload,
        other => return Err(ApiError::bad_request(format!("unknown action '{other}'"))),
    };
    let entry = Entry::new(format!("unit.{}", action_name(action)))
        .target("unit", format!("{}/{}", scope_label(&scope), unit));
    let result = app
        .agent
        .call(AgentRequest::UnitAction {
            scope,
            unit,
            action,
        })
        .await;
    match result {
        Ok(resp) => {
            app.audit.record(&user.actor(), entry).await?;
            Ok(Json(super::host::response_data(resp)?))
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

fn action_name(a: UnitAction) -> &'static str {
    match a {
        UnitAction::Start => "start",
        UnitAction::Stop => "stop",
        UnitAction::Restart => "restart",
        UnitAction::Reload => "reload",
    }
}

pub async fn daemon_reload(
    State(app): State<AppState>,
    user: CurrentUser,
    ApiQuery(q): ApiQuery<ScopeQuery>,
) -> ApiResult<Json<Value>> {
    user.require(Role::Admin)?;
    ensure_writable(&app)?;
    let scope = scope_from(q.user.as_deref())?;
    let entry = Entry::new("systemd.daemon_reload").target("scope", scope_label(&scope));
    match app.agent.call(AgentRequest::DaemonReload { scope }).await {
        Ok(_) => {
            app.audit.record(&user.actor(), entry).await?;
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

// --- Angeheftete Units -----------------------------------------------------

#[derive(Serialize, sqlx::FromRow)]
pub struct ManagedRow {
    id: i64,
    scope_kind: String,
    scope_user: String,
    unit_name: String,
    display_name: String,
    sort_order: i64,
    #[serde(serialize_with = "super::users::ser_bool")]
    alert_on_failed: i64,
    created_at: String,
}

/// Angeheftete Units mit aktuellem Zustand vom Agent.
pub async fn list_managed(State(app): State<AppState>, _u: CurrentUser) -> ApiResult<Json<Value>> {
    let rows: Vec<ManagedRow> =
        sqlx::query_as("SELECT * FROM managed_units ORDER BY sort_order, unit_name")
            .fetch_all(&app.db)
            .await?;
    let mut by_scope: std::collections::BTreeMap<(String, String), Vec<UnitName>> =
        Default::default();
    for r in &rows {
        if let Ok(n) = UnitName::parse(r.unit_name.clone()) {
            by_scope
                .entry((r.scope_kind.clone(), r.scope_user.clone()))
                .or_default()
                .push(n);
        }
    }
    let mut states: std::collections::HashMap<(String, String, String), Value> = Default::default();
    let mut agent_error = None;
    for ((kind, user), names) in by_scope {
        let scope = if kind == "user" {
            match LinuxUserName::parse(user.clone()) {
                Ok(u) => Scope::User { user: u },
                Err(_) => continue,
            }
        } else {
            Scope::System
        };
        match app
            .agent
            .list_units(ListUnitsParams {
                scope,
                kinds: vec![],
                names,
            })
            .await
        {
            Ok(units) => {
                for u in units {
                    states.insert(
                        (kind.clone(), user.clone(), u.name.clone()),
                        serde_json::to_value(&u).unwrap_or(Value::Null),
                    );
                }
            }
            Err(e) => agent_error = Some(e.to_string()),
        }
    }
    let items: Vec<Value> = rows
        .into_iter()
        .map(|r| {
            let state = states
                .get(&(
                    r.scope_kind.clone(),
                    r.scope_user.clone(),
                    r.unit_name.clone(),
                ))
                .cloned();
            let mut v = serde_json::to_value(&r).unwrap_or(json!({}));
            v["state"] = state.unwrap_or(Value::Null);
            v
        })
        .collect();
    Ok(Json(json!({ "items": items, "agent_error": agent_error })))
}

#[derive(Deserialize)]
pub struct AddManaged {
    unit_name: String,
    user: Option<String>,
    #[serde(default)]
    display_name: String,
    #[serde(default = "yes")]
    alert_on_failed: bool,
}

fn yes() -> bool {
    true
}

pub async fn add_managed(
    State(app): State<AppState>,
    user: CurrentUser,
    ApiJson(req): ApiJson<AddManaged>,
) -> ApiResult<Json<Value>> {
    user.require(Role::Operator)?;
    let unit = UnitName::parse(req.unit_name.trim())?;
    let scope = scope_from(req.user.as_deref())?;
    let (kind, scope_user) = match &scope {
        Scope::System => ("system", String::new()),
        Scope::User { user } => ("user", user.to_string()),
    };
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO managed_units (scope_kind, scope_user, unit_name, display_name, alert_on_failed,
            sort_order) VALUES (?, ?, ?, ?, ?, (SELECT COALESCE(MAX(sort_order), 0) + 1 FROM managed_units))
         RETURNING id",
    )
    .bind(kind)
    .bind(&scope_user)
    .bind(unit.as_str())
    .bind(req.display_name.trim())
    .bind(req.alert_on_failed)
    .fetch_one(&app.db)
    .await
    .map_err(|e| match &e {
        sqlx::Error::Database(d) if d.is_unique_violation() => {
            ApiError::Conflict("Diese Unit ist schon angeheftet.".into())
        }
        _ => e.into(),
    })?;
    app.audit
        .record(
            &user.actor(),
            Entry::new("unit.pin").target("unit", format!("{}/{}", scope_label(&scope), unit)),
        )
        .await?;
    Ok(Json(json!({ "id": id })))
}

#[derive(Deserialize)]
pub struct UpdateManaged {
    display_name: Option<String>,
    sort_order: Option<i64>,
    alert_on_failed: Option<bool>,
}

pub async fn update_managed(
    State(app): State<AppState>,
    user: CurrentUser,
    ApiPath(id): ApiPath<i64>,
    ApiJson(req): ApiJson<UpdateManaged>,
) -> ApiResult<Json<Value>> {
    user.require(Role::Operator)?;
    let n = sqlx::query(
        "UPDATE managed_units SET display_name = COALESCE(?, display_name), sort_order = COALESCE(?, sort_order),
            alert_on_failed = COALESCE(?, alert_on_failed) WHERE id = ?",
    )
    .bind(req.display_name.as_deref().map(str::trim))
    .bind(req.sort_order)
    .bind(req.alert_on_failed)
    .bind(id)
    .execute(&app.db)
    .await?
    .rows_affected();
    if n == 0 {
        return Err(ApiError::NotFound);
    }
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
pub struct Reorder {
    /// Alle angehefteten Units in der gewünschten Reihenfolge.
    ids: Vec<i64>,
}

/// Speichert die Reihenfolge aller angehefteten Units in einer Transaktion.
pub async fn reorder_managed(
    State(app): State<AppState>,
    user: CurrentUser,
    ApiJson(req): ApiJson<Reorder>,
) -> ApiResult<Json<Value>> {
    user.require(Role::Operator)?;
    let mut existing: Vec<i64> = sqlx::query_scalar("SELECT id FROM managed_units")
        .fetch_all(&app.db)
        .await?;
    let mut wanted = req.ids.clone();
    existing.sort_unstable();
    wanted.sort_unstable();
    if existing != wanted {
        return Err(ApiError::Conflict(
            "Die Liste der angehefteten Units hat sich geändert. Lade die Seite neu.".into(),
        ));
    }
    let mut tx = app.db.begin().await?;
    for (pos, id) in req.ids.iter().enumerate() {
        sqlx::query("UPDATE managed_units SET sort_order = ? WHERE id = ?")
            .bind(pos as i64 + 1)
            .bind(id)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(Json(json!({ "ok": true })))
}

pub async fn remove_managed(
    State(app): State<AppState>,
    user: CurrentUser,
    ApiPath(id): ApiPath<i64>,
) -> ApiResult<Json<Value>> {
    user.require(Role::Operator)?;
    let row: Option<(String, String, String)> =
        sqlx::query_as("SELECT scope_kind, scope_user, unit_name FROM managed_units WHERE id = ?")
            .bind(id)
            .fetch_optional(&app.db)
            .await?;
    let (kind, scope_user, unit) = row.ok_or(ApiError::NotFound)?;
    sqlx::query("DELETE FROM managed_units WHERE id = ?")
        .bind(id)
        .execute(&app.db)
        .await?;
    app.alerts
        .resolve(&format!("unit:{kind}:{scope_user}:{unit}"))
        .await?;
    app.audit
        .record(
            &user.actor(),
            Entry::new("unit.unpin").target("unit", format!("{kind}:{scope_user}/{unit}")),
        )
        .await?;
    Ok(Json(json!({ "ok": true })))
}

// --- Journal ---------------------------------------------------------------

#[derive(Debug, Deserialize)]
pub struct JournalParams {
    user: Option<String>,
    /// Kommagetrennte Unit-Namen.
    units: Option<String>,
    since: Option<String>,
    until: Option<String>,
    after_cursor: Option<String>,
    /// 0..7 oder Name (`err`, `warning`, ...).
    priority: Option<String>,
    contains: Option<String>,
    limit: Option<u32>,
}

fn parse_priority(p: &str) -> ApiResult<SyslogPriority> {
    if let Ok(n) = p.parse::<u8>() {
        return SyslogPriority::from_level(n)
            .ok_or_else(|| ApiError::bad_request("priority must be 0..7"));
    }
    serde_json::from_value(Value::String(p.to_string()))
        .map_err(|_| ApiError::bad_request(format!("unknown priority '{p}'")))
}

fn parse_time(s: &str) -> ApiResult<chrono::DateTime<chrono::Utc>> {
    db::parse_ts(s).ok_or_else(|| {
        ApiError::bad_request(format!("invalid timestamp '{s}' (RFC 3339 expected)"))
    })
}

impl JournalParams {
    fn to_query(&self, default_limit: u32) -> ApiResult<JournalQuery> {
        let units = match self.units.as_deref() {
            None | Some("") => vec![],
            Some(u) => u
                .split(',')
                .map(|n| UnitName::parse(n.trim()).map_err(ApiError::from))
                .collect::<ApiResult<Vec<_>>>()?,
        };
        let q = JournalQuery {
            scope: scope_from(self.user.as_deref())?,
            units,
            since: self.since.as_deref().map(parse_time).transpose()?,
            until: self.until.as_deref().map(parse_time).transpose()?,
            after_cursor: self
                .after_cursor
                .as_deref()
                .map(JournalCursor::parse)
                .transpose()?,
            max_priority: self.priority.as_deref().map(parse_priority).transpose()?,
            contains: self.contains.clone().filter(|c| !c.is_empty()),
            max_entries: self.limit.unwrap_or(default_limit),
        };
        q.check_limits().map_err(ApiError::bad_request)?;
        Ok(q)
    }
}

pub async fn journal(
    State(app): State<AppState>,
    _u: CurrentUser,
    ApiQuery(p): ApiQuery<JournalParams>,
) -> ApiResult<Json<Value>> {
    let q = p.to_query(500)?;
    passthrough(&app, AgentRequest::JournalQuery(q)).await
}

/// Live-Journal als SSE. Ereignisse: `entry`, `lagged`, `error`, `end`.
pub async fn journal_stream(
    State(app): State<AppState>,
    _u: CurrentUser,
    ApiQuery(p): ApiQuery<JournalParams>,
) -> ApiResult<Sse<impl Stream<Item = Result<Event, Infallible>>>> {
    let q = p.to_query(200)?;
    let upstream = app.agent.stream(AgentRequest::JournalFollow(q)).await?;
    let s = async_stream::stream! {
        futures::pin_mut!(upstream);
        while let Some(item) = upstream.next().await {
            match item {
                Ok(StreamItem::JournalEntry(e)) => {
                    if let Ok(ev) = Event::default().event("entry").json_data(&e) {
                        yield Ok(ev);
                    }
                }
                Ok(StreamItem::Lagged { skipped }) => {
                    yield Ok(Event::default().event("lagged").data(skipped.to_string()));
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
