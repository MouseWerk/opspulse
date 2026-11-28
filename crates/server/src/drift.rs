//! Config-Drift: Hashes überwachter Dateien vergleichen, Fassungen speichern.

use opspulse_shared::model::drift::{FileBody, FileHashOutcome, MAX_HASH_PATHS};
use opspulse_shared::names::AbsolutePath;
use serde_json::json;

use crate::agent::AgentCallError;
use crate::alerts::{AlertSpec, Severity};
use crate::db;
use crate::state::AppState;

#[derive(Debug, sqlx::FromRow)]
struct Watch {
    id: i64,
    path: String,
    label: String,
    store_content: i64,
    max_content_bytes: i64,
    baseline_sha256: Option<String>,
    last_sha256: Option<String>,
    last_status: String,
    check_interval_seconds: i64,
}

#[derive(Debug)]
pub enum DriftError {
    Db(sqlx::Error),
    Agent(AgentCallError),
}

impl From<sqlx::Error> for DriftError {
    fn from(e: sqlx::Error) -> Self {
        Self::Db(e)
    }
}

impl From<AgentCallError> for DriftError {
    fn from(e: AgentCallError) -> Self {
        Self::Agent(e)
    }
}

impl std::fmt::Display for DriftError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Db(e) => write!(f, "database: {e}"),
            Self::Agent(e) => write!(f, "agent: {e}"),
        }
    }
}

/// Prüft die angegebenen (oder alle fälligen) Überwachungen.
pub async fn check(app: &AppState, only: Option<i64>) -> Result<usize, DriftError> {
    let now = chrono::Utc::now();
    let watches: Vec<Watch> = match only {
        Some(id) => {
            sqlx::query_as(
                "SELECT id, path, label, store_content, max_content_bytes, baseline_sha256, last_sha256, last_status,
                        check_interval_seconds FROM drift_watches WHERE id = ?",
            )
            .bind(id)
            .fetch_all(&app.db)
            .await?
        }
        None => {
            sqlx::query_as(
                "SELECT id, path, label, store_content, max_content_bytes, baseline_sha256, last_sha256, last_status,
                        check_interval_seconds FROM drift_watches
                 WHERE enabled = 1 AND (next_check_at IS NULL OR next_check_at <= ?) ORDER BY next_check_at LIMIT ?",
            )
            .bind(db::ts(now))
            .bind(MAX_HASH_PATHS as i64)
            .fetch_all(&app.db)
            .await?
        }
    };
    if watches.is_empty() {
        return Ok(0);
    }
    let mut paths = Vec::with_capacity(watches.len());
    for w in &watches {
        match AbsolutePath::parse(w.path.clone()) {
            Ok(p) => paths.push(p),
            Err(_) => {
                set_status(app, w, "error", Some("invalid path"), None, now).await?;
            }
        }
    }
    let results = app.agent.hash_files(paths).await?;
    for w in &watches {
        let Some(r) = results.iter().find(|r| r.path.as_str() == w.path) else {
            continue;
        };
        handle(app, w, &r.outcome, now).await?;
    }
    Ok(watches.len())
}

async fn set_status(
    app: &AppState,
    w: &Watch,
    status: &str,
    error: Option<&str>,
    sha: Option<&str>,
    now: chrono::DateTime<chrono::Utc>,
) -> Result<(), sqlx::Error> {
    let next = db::ts(now + chrono::Duration::seconds(w.check_interval_seconds));
    sqlx::query(
        "UPDATE drift_watches SET last_status = ?, last_error = ?, last_checked_at = ?, next_check_at = ?,
            last_sha256 = COALESCE(?, last_sha256) WHERE id = ?",
    )
    .bind(status)
    .bind(error)
    .bind(db::ts(now))
    .bind(next)
    .bind(sha)
    .bind(w.id)
    .execute(&app.db)
    .await?;
    Ok(())
}

fn fingerprint(w: &Watch) -> String {
    format!("drift:{}", w.id)
}

fn display(w: &Watch) -> String {
    if w.label.is_empty() {
        w.path.clone()
    } else {
        format!("{} ({})", w.label, w.path)
    }
}

async fn handle(
    app: &AppState,
    w: &Watch,
    outcome: &FileHashOutcome,
    now: chrono::DateTime<chrono::Utc>,
) -> Result<(), DriftError> {
    match outcome {
        FileHashOutcome::Present { sha256, metadata } => {
            let sha = sha256.as_str();
            let changed = w.last_sha256.as_deref() != Some(sha);
            if changed || w.last_status == "missing" {
                // Inhalt holen, um Fassung und Diff zu speichern.
                let (state, content) = if w.store_content != 0 {
                    let max = u32::try_from(w.max_content_bytes).unwrap_or(0);
                    match app
                        .agent
                        .read_file(
                            AbsolutePath::parse(w.path.clone()).map_err(|e| {
                                DriftError::Agent(AgentCallError::Protocol(e.to_string()))
                            })?,
                            max,
                        )
                        .await
                    {
                        Ok(f) => match f.body {
                            FileBody::Text(t) => ("stored", Some(t)),
                            FileBody::Binary => ("binary", None),
                            FileBody::TooLarge => ("too_large", None),
                        },
                        Err(_) => ("not_stored", None),
                    }
                } else {
                    ("not_stored", None)
                };
                let prev: Option<(i64, Option<String>)> = sqlx::query_as(
                    "SELECT id, content FROM drift_revisions WHERE watch_id = ? ORDER BY id DESC LIMIT 1",
                )
                .bind(w.id)
                .fetch_optional(&app.db)
                .await?;
                let diff = match (&prev, &content) {
                    (Some((_, Some(old))), Some(new)) => {
                        Some(crate::diff::unified(old, new, "vorher", "jetzt"))
                    }
                    _ => None,
                };
                sqlx::query(
                    "INSERT INTO drift_revisions (watch_id, previous_revision_id, observed_at, sha256, size_bytes, mode,
                        uid, gid, selinux_context, content_state, content, diff_from_previous)
                     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
                )
                .bind(w.id)
                .bind(prev.as_ref().map(|p| p.0))
                .bind(db::ts(now))
                .bind(sha)
                .bind(i64::try_from(metadata.size_bytes).unwrap_or(i64::MAX))
                .bind(i64::from(metadata.mode))
                .bind(i64::from(metadata.uid))
                .bind(i64::from(metadata.gid))
                .bind(&metadata.selinux_context)
                .bind(state)
                .bind(&content)
                .bind(&diff)
                .execute(&app.db)
                .await?;
                sqlx::query("UPDATE drift_watches SET last_changed_at = ? WHERE id = ?")
                    .bind(db::ts(now))
                    .bind(w.id)
                    .execute(&app.db)
                    .await?;
            }
            // Erster Stand wird automatisch zur Baseline.
            let baseline = match &w.baseline_sha256 {
                Some(b) => b.clone(),
                None => {
                    sqlx::query("UPDATE drift_watches SET baseline_sha256 = ?, baseline_set_at = ? WHERE id = ?")
                        .bind(sha)
                        .bind(db::ts(now))
                        .bind(w.id)
                        .execute(&app.db)
                        .await?;
                    sha.to_string()
                }
            };
            if baseline == sha {
                set_status(app, w, "in_sync", None, Some(sha), now).await?;
                app.alerts.resolve(&fingerprint(w)).await?;
            } else {
                set_status(app, w, "drifted", None, Some(sha), now).await?;
                app.alerts
                    .fire(
                        AlertSpec::new("drift", w.id, fingerprint(w), Severity::Warning, format!("Konfiguration geändert: {}", display(w)))
                            .message("Die Datei weicht vom bestätigten Stand ab. Prüfe den Diff und bestätige den neuen Stand oder setze die Datei zurück.")
                            .labels(json!({ "watch_id": w.id, "path": w.path })),
                        changed,
                    )
                    .await?;
            }
        }
        FileHashOutcome::Missing => {
            if w.last_status != "missing" {
                sqlx::query(
                    "INSERT INTO drift_revisions (watch_id, previous_revision_id, observed_at, content_state)
                     VALUES (?, (SELECT id FROM drift_revisions WHERE watch_id = ? ORDER BY id DESC LIMIT 1), ?, 'missing')",
                )
                .bind(w.id)
                .bind(w.id)
                .bind(db::ts(now))
                .execute(&app.db)
                .await?;
            }
            set_status(app, w, "missing", None, None, now).await?;
            sqlx::query("UPDATE drift_watches SET last_sha256 = NULL WHERE id = ?")
                .bind(w.id)
                .execute(&app.db)
                .await?;
            app.alerts
                .fire(
                    AlertSpec::new(
                        "drift",
                        w.id,
                        fingerprint(w),
                        Severity::Critical,
                        format!("Überwachte Datei fehlt: {}", display(w)),
                    )
                    .labels(json!({ "watch_id": w.id, "path": w.path })),
                    false,
                )
                .await?;
        }
        FileHashOutcome::NotAllowed => {
            set_status(
                app,
                w,
                "not_allowed",
                Some("Pfad steht nicht in drift_paths der Agent-Konfiguration"),
                None,
                now,
            )
            .await?;
        }
        FileHashOutcome::NotRegularFile => {
            set_status(app, w, "error", Some("kein reguläres File"), None, now).await?;
        }
        FileHashOutcome::Error { message } => {
            set_status(app, w, "error", Some(message), None, now).await?;
        }
    }
    Ok(())
}
