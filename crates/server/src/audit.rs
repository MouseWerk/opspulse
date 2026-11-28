//! Unveränderliches Audit-Log mit Hash-Kette.
//!
//! `entry_hash = SHA-256(prev_hash ␟ feld1 ␟ feld2 ...)`. Fehlende Werte gehen
//! als `\u{0}` ein, damit `NULL` und Leerstring verschiedene Hashes ergeben.
//! Schreiben ist über einen prozessweiten Mutex serialisiert, damit die Kette
//! linear bleibt (der Server ist der einzige Schreiber der Datenbank).

use std::sync::Arc;

use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use tokio::sync::Mutex;

use crate::db::{self, Db};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ActorKind {
    User,
    ApiToken,
    System,
}

impl ActorKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::ApiToken => "api_token",
            Self::System => "system",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Success,
    Failure,
    Denied,
}

impl Outcome {
    fn as_str(self) -> &'static str {
        match self {
            Self::Success => "success",
            Self::Failure => "failure",
            Self::Denied => "denied",
        }
    }
}

/// Wer eine Aktion ausgelöst hat.
#[derive(Debug, Clone)]
pub struct Actor {
    pub user_id: Option<i64>,
    pub name: String,
    pub kind: ActorKind,
    pub ip: Option<String>,
}

impl Actor {
    pub fn system() -> Self {
        Self {
            user_id: None,
            name: "system".into(),
            kind: ActorKind::System,
            ip: None,
        }
    }
}

/// Ein neuer Eintrag. Mit den Builder-Methoden ergänzen, dann [`Audit::record`].
#[derive(Debug, Clone)]
pub struct Entry {
    pub action: String,
    pub target_type: Option<String>,
    pub target_id: Option<String>,
    pub outcome: Outcome,
    pub before: Option<String>,
    pub after: Option<String>,
    pub diff: Option<String>,
    pub metadata: Value,
}

impl Entry {
    pub fn new(action: impl Into<String>) -> Self {
        Self {
            action: action.into(),
            target_type: None,
            target_id: None,
            outcome: Outcome::Success,
            before: None,
            after: None,
            diff: None,
            metadata: Value::Object(Default::default()),
        }
    }

    pub fn target(mut self, kind: impl Into<String>, id: impl ToString) -> Self {
        self.target_type = Some(kind.into());
        self.target_id = Some(id.to_string());
        self
    }

    pub fn outcome(mut self, o: Outcome) -> Self {
        self.outcome = o;
        self
    }

    pub fn failed(self) -> Self {
        self.outcome(Outcome::Failure)
    }

    /// Vorher/Nachher als Text; der Diff wird automatisch berechnet.
    pub fn change(mut self, before: Option<String>, after: Option<String>) -> Self {
        let b = before.clone().unwrap_or_default();
        let a = after.clone().unwrap_or_default();
        if b != a {
            self.diff = Some(crate::diff::unified(&b, &a, "vorher", "nachher"));
        }
        self.before = before;
        self.after = after;
        self
    }

    pub fn meta(mut self, metadata: Value) -> Self {
        self.metadata = metadata;
        self
    }
}

#[derive(Clone)]
pub struct Audit {
    db: Db,
    lock: Arc<Mutex<()>>,
}

#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct AuditRow {
    pub id: i64,
    pub occurred_at: String,
    pub actor_user_id: Option<i64>,
    pub actor_name: String,
    pub actor_kind: String,
    pub source_ip: Option<String>,
    pub action: String,
    pub target_type: Option<String>,
    pub target_id: Option<String>,
    pub outcome: String,
    pub before_state: Option<String>,
    pub after_state: Option<String>,
    pub diff: Option<String>,
    pub metadata: String,
    pub prev_hash: Option<String>,
    pub entry_hash: String,
}

#[derive(Debug, Serialize)]
pub struct VerifyReport {
    pub entries_checked: i64,
    pub intact: bool,
    /// Erster Eintrag, dessen Hash nicht passt.
    pub first_broken_id: Option<i64>,
}

fn opt(s: &Option<String>) -> &str {
    s.as_deref().unwrap_or("\u{0}")
}

fn compute_hash(row: &AuditRow) -> String {
    let user = row
        .actor_user_id
        .map(|v| v.to_string())
        .unwrap_or_else(|| "\u{0}".into());
    let fields: [&str; 15] = [
        opt(&row.prev_hash),
        &row.occurred_at,
        &user,
        &row.actor_name,
        &row.actor_kind,
        opt(&row.source_ip),
        &row.action,
        opt(&row.target_type),
        opt(&row.target_id),
        &row.outcome,
        opt(&row.before_state),
        opt(&row.after_state),
        opt(&row.diff),
        &row.metadata,
        "v1",
    ];
    let mut h = Sha256::new();
    for (i, f) in fields.iter().enumerate() {
        if i > 0 {
            h.update([0x1f]);
        }
        h.update(f.as_bytes());
    }
    hex::encode(h.finalize())
}

impl Audit {
    pub fn new(db: Db) -> Self {
        Self {
            db,
            lock: Arc::new(Mutex::new(())),
        }
    }

    /// Schreibt einen Eintrag. Fehler werden geloggt und zurückgegeben; der
    /// Aufrufer entscheidet, ob die Aktion daran scheitert.
    pub async fn record(&self, actor: &Actor, entry: Entry) -> Result<i64, sqlx::Error> {
        let _guard = self.lock.lock().await;
        let prev: Option<String> =
            sqlx::query_scalar("SELECT entry_hash FROM audit_log ORDER BY id DESC LIMIT 1")
                .fetch_optional(&self.db)
                .await?;
        let mut row = AuditRow {
            id: 0,
            occurred_at: db::now(),
            actor_user_id: actor.user_id,
            actor_name: actor.name.clone(),
            actor_kind: actor.kind.as_str().into(),
            source_ip: actor.ip.clone(),
            action: entry.action,
            target_type: entry.target_type,
            target_id: entry.target_id,
            outcome: entry.outcome.as_str().into(),
            before_state: entry.before,
            after_state: entry.after,
            diff: entry.diff,
            metadata: entry.metadata.to_string(),
            prev_hash: prev,
            entry_hash: String::new(),
        };
        row.entry_hash = compute_hash(&row);
        let id = sqlx::query_scalar(
            "INSERT INTO audit_log (occurred_at, actor_user_id, actor_name, actor_kind, source_ip, action,
                target_type, target_id, outcome, before_state, after_state, diff, metadata, prev_hash, entry_hash)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?) RETURNING id",
        )
        .bind(&row.occurred_at)
        .bind(row.actor_user_id)
        .bind(&row.actor_name)
        .bind(&row.actor_kind)
        .bind(&row.source_ip)
        .bind(&row.action)
        .bind(&row.target_type)
        .bind(&row.target_id)
        .bind(&row.outcome)
        .bind(&row.before_state)
        .bind(&row.after_state)
        .bind(&row.diff)
        .bind(&row.metadata)
        .bind(&row.prev_hash)
        .bind(&row.entry_hash)
        .fetch_one(&self.db)
        .await;
        if let Err(e) = &id {
            tracing::error!(error = %e, action = %row.action, "failed to write audit entry");
        }
        id
    }

    /// Prüft die gesamte Kette in Blöcken.
    pub async fn verify(&self) -> Result<VerifyReport, sqlx::Error> {
        let mut last_id = 0i64;
        let mut prev: Option<String> = None;
        let mut checked = 0i64;
        loop {
            let rows: Vec<AuditRow> =
                sqlx::query_as("SELECT * FROM audit_log WHERE id > ? ORDER BY id LIMIT 1000")
                    .bind(last_id)
                    .fetch_all(&self.db)
                    .await?;
            if rows.is_empty() {
                break;
            }
            for row in rows {
                checked += 1;
                if row.prev_hash != prev || compute_hash(&row) != row.entry_hash {
                    return Ok(VerifyReport {
                        entries_checked: checked,
                        intact: false,
                        first_broken_id: Some(row.id),
                    });
                }
                prev = Some(row.entry_hash.clone());
                last_id = row.id;
            }
        }
        Ok(VerifyReport {
            entries_checked: checked,
            intact: true,
            first_broken_id: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn chain_verifies_and_detects_tampering() {
        let pool = db::test_pool().await;
        let audit = Audit::new(pool.clone());
        let actor = Actor::system();
        for i in 0..5 {
            audit
                .record(&actor, Entry::new("test.action").target("thing", i))
                .await
                .unwrap();
        }
        let r = audit.verify().await.unwrap();
        assert!(r.intact);
        assert_eq!(r.entries_checked, 5);

        // Manipulation am Trigger vorbei: Trigger entfernen, Zeile ändern.
        sqlx::query("DROP TRIGGER audit_log_no_update")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("UPDATE audit_log SET actor_name = 'mallory' WHERE id = 3")
            .execute(&pool)
            .await
            .unwrap();
        let r = audit.verify().await.unwrap();
        assert!(!r.intact);
        assert_eq!(r.first_broken_id, Some(3));
    }

    #[tokio::test]
    async fn update_and_delete_are_blocked() {
        let pool = db::test_pool().await;
        let audit = Audit::new(pool.clone());
        audit
            .record(&Actor::system(), Entry::new("x"))
            .await
            .unwrap();
        assert!(
            sqlx::query("UPDATE audit_log SET action='y'")
                .execute(&pool)
                .await
                .is_err()
        );
        assert!(
            sqlx::query("DELETE FROM audit_log")
                .execute(&pool)
                .await
                .is_err()
        );
    }
}
