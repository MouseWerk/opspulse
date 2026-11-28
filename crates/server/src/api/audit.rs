//! Audit-Log lesen und prüfen.

use axum::Json;
use axum::body::Body;
use axum::extract::State;
use axum::http::{HeaderValue, header};
use axum::response::Response;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::audit::{AuditRow, Entry, VerifyReport};
use crate::auth::{CurrentUser, Role};
use crate::error::{ApiError, ApiQuery, ApiResult};
use crate::state::AppState;

use super::Page;

#[derive(Deserialize, Clone)]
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

/// Eigene Felder statt `#[serde(flatten)]`: serde_urlencoded liefert bei
/// flatten nur Texte, Zahlenfelder ließen sich dann nicht lesen.
#[derive(Deserialize, Clone)]
pub struct ExportQuery {
    /// `csv` (Standard) oder `jsonl` (eine JSON-Zeile je Eintrag).
    format: Option<String>,
    action: Option<String>,
    actor: Option<String>,
    target_type: Option<String>,
    target_id: Option<String>,
    outcome: Option<String>,
    since: Option<String>,
    until: Option<String>,
}

impl ExportQuery {
    fn filter(&self) -> AuditFilter {
        AuditFilter {
            limit: None,
            before_id: None,
            action: self.action.clone(),
            actor: self.actor.clone(),
            target_type: self.target_type.clone(),
            target_id: self.target_id.clone(),
            outcome: self.outcome.clone(),
            since: self.since.clone(),
            until: self.until.clone(),
        }
    }
}

const EXPORT_BATCH: i64 = 1000;

async fn export_batch(
    app: &AppState,
    f: &AuditFilter,
    after_id: i64,
) -> Result<Vec<AuditRow>, sqlx::Error> {
    let action_prefix = f.action.as_ref().map(|a| format!("{a}%"));
    sqlx::query_as(
        "SELECT * FROM audit_log
         WHERE id > ?
           AND (? IS NULL OR action LIKE ?)
           AND (? IS NULL OR actor_name = ?)
           AND (? IS NULL OR target_type = ?)
           AND (? IS NULL OR target_id = ?)
           AND (? IS NULL OR outcome = ?)
           AND (? IS NULL OR occurred_at >= ?)
           AND (? IS NULL OR occurred_at < ?)
         ORDER BY id LIMIT ?",
    )
    .bind(after_id)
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
    .bind(EXPORT_BATCH)
    .fetch_all(&app.db)
    .await
}

const CSV_COLUMNS: [&str; 16] = [
    "id",
    "occurred_at",
    "actor_user_id",
    "actor_name",
    "actor_kind",
    "source_ip",
    "action",
    "target_type",
    "target_id",
    "outcome",
    "before_state",
    "after_state",
    "diff",
    "metadata",
    "prev_hash",
    "entry_hash",
];

/// Ein CSV-Feld nach RFC 4180. Werte, die eine Tabellenkalkulation als Formel
/// lesen würde (`=`, `+`, `-`, `@` am Anfang), bekommen ein `'` vorangestellt.
pub fn csv_field(v: &str) -> String {
    let guarded = if v.starts_with(['=', '+', '-', '@', '\t', '\r']) {
        format!("'{v}")
    } else {
        v.to_string()
    };
    if guarded.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", guarded.replace('"', "\"\""))
    } else {
        guarded
    }
}

fn csv_row(r: &AuditRow) -> String {
    let o = |v: &Option<String>| v.clone().unwrap_or_default();
    let fields = [
        r.id.to_string(),
        r.occurred_at.clone(),
        r.actor_user_id.map(|v| v.to_string()).unwrap_or_default(),
        r.actor_name.clone(),
        r.actor_kind.clone(),
        o(&r.source_ip),
        r.action.clone(),
        o(&r.target_type),
        o(&r.target_id),
        r.outcome.clone(),
        o(&r.before_state),
        o(&r.after_state),
        o(&r.diff),
        r.metadata.clone(),
        o(&r.prev_hash),
        r.entry_hash.clone(),
    ];
    let mut line = fields
        .iter()
        .map(|f| csv_field(f))
        .collect::<Vec<_>>()
        .join(",");
    line.push_str("\r\n");
    line
}

/// Export des (gefilterten) Audit-Logs, aufsteigend nach ID und mit beiden
/// Hashes, damit sich die Kette auch außerhalb von OpsPulse prüfen lässt.
pub async fn export(
    State(app): State<AppState>,
    user: CurrentUser,
    ApiQuery(q): ApiQuery<ExportQuery>,
) -> ApiResult<Response> {
    user.require(Role::Admin)?;
    let jsonl = match q.format.as_deref() {
        None | Some("csv") => false,
        Some("jsonl") => true,
        Some(other) => return Err(ApiError::bad_request(format!("unknown format '{other}'"))),
    };
    app.audit
        .record(
            &user.actor(),
            Entry::new("audit.export")
                .meta(json!({ "format": if jsonl { "jsonl" } else { "csv" } })),
        )
        .await?;

    let filter = q.filter();
    let app2 = app.clone();
    let stream = async_stream::stream! {
        if !jsonl {
            let mut head = CSV_COLUMNS.join(",");
            head.push_str("\r\n");
            yield Ok::<_, std::io::Error>(head);
        }
        let mut after = 0i64;
        loop {
            let rows = match export_batch(&app2, &filter, after).await {
                Ok(r) => r,
                Err(e) => {
                    tracing::error!(error = %e, "audit export failed");
                    yield Err(std::io::Error::other("database error"));
                    break;
                }
            };
            if rows.is_empty() {
                break;
            }
            let mut chunk = String::new();
            for r in &rows {
                if jsonl {
                    let mut v = serde_json::to_value(r).unwrap_or(json!({}));
                    v["metadata"] = serde_json::from_str(&r.metadata).unwrap_or(json!({}));
                    chunk.push_str(&v.to_string());
                    chunk.push('\n');
                } else {
                    chunk.push_str(&csv_row(r));
                }
                after = r.id;
            }
            yield Ok(chunk);
            if (rows.len() as i64) < EXPORT_BATCH {
                break;
            }
        }
    };

    let date = chrono::Utc::now().format("%Y%m%d-%H%M");
    let (ctype, ext) = if jsonl {
        ("application/x-ndjson; charset=utf-8", "jsonl")
    } else {
        ("text/csv; charset=utf-8", "csv")
    };
    let mut resp = Response::new(Body::from_stream(stream));
    let h = resp.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static(ctype));
    if let Ok(v) = HeaderValue::from_str(&format!(
        "attachment; filename=\"opspulse-audit-{date}.{ext}\""
    )) {
        h.insert(header::CONTENT_DISPOSITION, v);
    }
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok(resp)
}

#[cfg(test)]
mod tests {
    use super::csv_field;

    #[test]
    fn csv_quoting_and_formula_guard() {
        assert_eq!(csv_field("plain"), "plain");
        assert_eq!(csv_field("a,b"), "\"a,b\"");
        assert_eq!(csv_field("say \"hi\""), "\"say \"\"hi\"\"\"");
        assert_eq!(csv_field("line\nbreak"), "\"line\nbreak\"");
        assert_eq!(csv_field("=cmd()"), "'=cmd()");
        assert_eq!(csv_field("-1+1"), "'-1+1");
        assert_eq!(csv_field("@x,y"), "\"'@x,y\"");
    }
}
