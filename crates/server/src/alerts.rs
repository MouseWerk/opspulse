//! Alerts aller Module und ihre Benachrichtigung.
//!
//! Pro Fingerprint gibt es höchstens einen offenen Alert. [`Alerts::fire`]
//! legt ihn an oder aktualisiert ihn; benachrichtigt wird beim Anlegen, bei
//! geänderter Schwere und wenn der Aufrufer es ausdrücklich verlangt (z. B.
//! neue TLS-Warnstufe). [`Alerts::resolve`] schließt ihn.

use serde::Serialize;
use serde_json::{Value, json};

use crate::db::{self, Db};
use crate::relay;
use crate::state::{LiveBus, LiveEvent};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Info,
    Warning,
    Critical,
}

impl Severity {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Info => "info",
            Self::Warning => "warning",
            Self::Critical => "critical",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "info" => Some(Self::Info),
            "warning" => Some(Self::Warning),
            "critical" => Some(Self::Critical),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct AlertSpec {
    pub source_type: &'static str,
    pub source_ref: String,
    pub fingerprint: String,
    pub severity: Severity,
    pub title: String,
    pub message: String,
    pub labels: Value,
}

impl AlertSpec {
    pub fn new(
        source_type: &'static str,
        source_ref: impl ToString,
        fingerprint: impl Into<String>,
        severity: Severity,
        title: impl Into<String>,
    ) -> Self {
        Self {
            source_type,
            source_ref: source_ref.to_string(),
            fingerprint: fingerprint.into(),
            severity,
            title: title.into(),
            message: String::new(),
            labels: json!({}),
        }
    }

    pub fn message(mut self, m: impl Into<String>) -> Self {
        self.message = m.into();
        self
    }

    pub fn labels(mut self, l: Value) -> Self {
        self.labels = l;
        self
    }
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct AlertRow {
    pub id: i64,
    pub source_type: String,
    pub source_ref: String,
    pub fingerprint: String,
    pub severity: String,
    pub state: String,
    pub title: String,
    pub message: String,
    pub labels: String,
    pub first_fired_at: String,
    pub last_fired_at: String,
    pub resolved_at: Option<String>,
    pub acknowledged_at: Option<String>,
    pub acknowledged_by_user_id: Option<i64>,
    pub notification_event_id: Option<i64>,
    pub last_notified_at: Option<String>,
}

#[derive(Clone)]
pub struct Alerts {
    db: Db,
    live: LiveBus,
}

impl Alerts {
    pub fn new(db: Db, live: LiveBus) -> Self {
        Self { db, live }
    }

    async fn open(&self, fingerprint: &str) -> Result<Option<AlertRow>, sqlx::Error> {
        sqlx::query_as("SELECT * FROM alerts WHERE fingerprint = ? AND state = 'firing'")
            .bind(fingerprint)
            .fetch_optional(&self.db)
            .await
    }

    /// Meldet einen Alert. Liefert die ID.
    pub async fn fire(&self, spec: AlertSpec, force_notify: bool) -> Result<i64, sqlx::Error> {
        let now = db::now();
        let labels = spec.labels.to_string();
        let (id, notify) = match self.open(&spec.fingerprint).await? {
            None => {
                let id: i64 = sqlx::query_scalar(
                    "INSERT INTO alerts (source_type, source_ref, fingerprint, severity, title, message, labels,
                        first_fired_at, last_fired_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?) RETURNING id",
                )
                .bind(spec.source_type)
                .bind(&spec.source_ref)
                .bind(&spec.fingerprint)
                .bind(spec.severity.as_str())
                .bind(&spec.title)
                .bind(&spec.message)
                .bind(&labels)
                .bind(&now)
                .bind(&now)
                .fetch_one(&self.db)
                .await?;
                tracing::info!(fingerprint = %spec.fingerprint, severity = spec.severity.as_str(), "alert firing");
                (id, true)
            }
            Some(existing) => {
                let changed = existing.severity != spec.severity.as_str();
                sqlx::query(
                    "UPDATE alerts SET severity = ?, title = ?, message = ?, labels = ?, last_fired_at = ?,
                        acknowledged_at = CASE WHEN ? THEN NULL ELSE acknowledged_at END,
                        acknowledged_by_user_id = CASE WHEN ? THEN NULL ELSE acknowledged_by_user_id END
                     WHERE id = ?",
                )
                .bind(spec.severity.as_str())
                .bind(&spec.title)
                .bind(&spec.message)
                .bind(&labels)
                .bind(&now)
                .bind(changed)
                .bind(changed)
                .bind(existing.id)
                .execute(&self.db)
                .await?;
                (existing.id, changed || force_notify)
            }
        };
        if notify {
            self.notify(id, "alert.firing", false).await?;
            self.publish(id).await;
        }
        Ok(id)
    }

    /// Schließt den offenen Alert zum Fingerprint. `true`, wenn einer offen war.
    pub async fn resolve(&self, fingerprint: &str) -> Result<bool, sqlx::Error> {
        let Some(open) = self.open(fingerprint).await? else {
            return Ok(false);
        };
        sqlx::query("UPDATE alerts SET state = 'resolved', resolved_at = ? WHERE id = ?")
            .bind(db::now())
            .bind(open.id)
            .execute(&self.db)
            .await?;
        tracing::info!(fingerprint, "alert resolved");
        self.notify(open.id, "alert.resolved", true).await?;
        self.publish(open.id).await;
        Ok(true)
    }

    /// Schließt alle offenen Alerts, deren Fingerprint mit `prefix` beginnt,
    /// außer den in `keep` genannten.
    pub async fn resolve_prefix_except(
        &self,
        prefix: &str,
        keep: &[String],
    ) -> Result<(), sqlx::Error> {
        let open: Vec<String> = sqlx::query_scalar(
            "SELECT fingerprint FROM alerts WHERE state = 'firing' AND substr(fingerprint, 1, length(?)) = ?",
        )
        .bind(prefix)
        .bind(prefix)
        .fetch_all(&self.db)
        .await?;
        for fp in open {
            if !keep.contains(&fp) {
                self.resolve(&fp).await?;
            }
        }
        Ok(())
    }

    async fn publish(&self, id: i64) {
        if let Ok(Some(a)) = sqlx::query_as::<_, AlertRow>("SELECT * FROM alerts WHERE id = ?")
            .bind(id)
            .fetch_optional(&self.db)
            .await
        {
            self.live.publish(LiveEvent::AlertChanged {
                id: a.id,
                fingerprint: a.fingerprint,
                state: a.state,
                severity: a.severity,
                title: a.title,
            });
        }
    }

    /// Legt ein Event an und stellt es allen passenden Zielen zu.
    async fn notify(
        &self,
        alert_id: i64,
        event_type: &str,
        resolving: bool,
    ) -> Result<(), sqlx::Error> {
        let alert: AlertRow = sqlx::query_as("SELECT * FROM alerts WHERE id = ?")
            .bind(alert_id)
            .fetch_one(&self.db)
            .await?;
        let targets: Vec<i64> = sqlx::query_scalar(
            "SELECT DISTINCT r.target_id FROM alert_rules r
             JOIN notification_targets t ON t.id = r.target_id AND t.enabled = 1
             WHERE r.enabled = 1
               AND (r.source_type IS NULL OR r.source_type = ?)
               AND (CASE r.min_severity WHEN 'info' THEN 0 WHEN 'warning' THEN 1 ELSE 2 END)
                   <= (CASE ? WHEN 'info' THEN 0 WHEN 'warning' THEN 1 ELSE 2 END)
               AND (? = 0 OR r.notify_on_resolve = 1)",
        )
        .bind(&alert.source_type)
        .bind(&alert.severity)
        .bind(resolving)
        .fetch_all(&self.db)
        .await?;
        if targets.is_empty() {
            return Ok(());
        }
        let payload = alert_payload(&alert);
        let event_id = relay::enqueue_event(
            &self.db, "alert", None, event_type, None, &payload, &targets,
        )
        .await?;
        sqlx::query(
            "UPDATE alerts SET notification_event_id = ?, last_notified_at = ? WHERE id = ?",
        )
        .bind(event_id)
        .bind(db::now())
        .bind(alert_id)
        .execute(&self.db)
        .await?;
        Ok(())
    }

    /// Erinnerungen für offene, nicht quittierte Alerts.
    pub async fn send_reminders(&self) -> Result<(), sqlx::Error> {
        #[derive(sqlx::FromRow)]
        struct Due {
            alert_id: i64,
            target_id: i64,
        }
        let now = chrono::Utc::now();
        let due: Vec<Due> = sqlx::query_as(
            "SELECT a.id AS alert_id, r.target_id FROM alerts a
             JOIN alert_rules r ON r.enabled = 1 AND r.repeat_every_seconds IS NOT NULL
               AND (r.source_type IS NULL OR r.source_type = a.source_type)
               AND (CASE r.min_severity WHEN 'info' THEN 0 WHEN 'warning' THEN 1 ELSE 2 END)
                   <= (CASE a.severity WHEN 'info' THEN 0 WHEN 'warning' THEN 1 ELSE 2 END)
             JOIN notification_targets t ON t.id = r.target_id AND t.enabled = 1
             WHERE a.state = 'firing' AND a.acknowledged_at IS NULL
               AND strftime('%s', ?) - strftime('%s', COALESCE(a.last_notified_at, a.first_fired_at))
                   >= r.repeat_every_seconds",
        )
        .bind(db::ts(now))
        .fetch_all(&self.db)
        .await?;
        let mut by_alert: std::collections::BTreeMap<i64, Vec<i64>> = Default::default();
        for d in due {
            by_alert.entry(d.alert_id).or_default().push(d.target_id);
        }
        for (alert_id, targets) in by_alert {
            let alert: AlertRow = sqlx::query_as("SELECT * FROM alerts WHERE id = ?")
                .bind(alert_id)
                .fetch_one(&self.db)
                .await?;
            relay::enqueue_event(
                &self.db,
                "alert",
                None,
                "alert.reminder",
                None,
                &alert_payload(&alert),
                &targets,
            )
            .await?;
            sqlx::query("UPDATE alerts SET last_notified_at = ? WHERE id = ?")
                .bind(db::ts(now))
                .bind(alert_id)
                .execute(&self.db)
                .await?;
        }
        Ok(())
    }
}

fn alert_payload(a: &AlertRow) -> Value {
    json!({
        "alert": {
            "id": a.id,
            "source_type": a.source_type,
            "source_ref": a.source_ref,
            "fingerprint": a.fingerprint,
            "severity": a.severity,
            "state": a.state,
            "title": a.title,
            "message": a.message,
            "labels": serde_json::from_str::<Value>(&a.labels).unwrap_or(json!({})),
            "first_fired_at": a.first_fired_at,
            "last_fired_at": a.last_fired_at,
            "resolved_at": a.resolved_at,
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn setup() -> (Db, Alerts, i64) {
        let pool = db::test_pool().await;
        let alerts = Alerts::new(pool.clone(), LiveBus::default());
        let target: i64 = sqlx::query_scalar(
            "INSERT INTO notification_targets (name, kind, config) VALUES ('mm', 'mattermost', '{\"url\":\"http://x\"}') RETURNING id",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO alert_rules (name, min_severity, target_id) VALUES ('all', 'warning', ?)",
        )
        .bind(target)
        .execute(&pool)
        .await
        .unwrap();
        (pool, alerts, target)
    }

    async fn deliveries(pool: &Db) -> i64 {
        sqlx::query_scalar("SELECT COUNT(*) FROM deliveries")
            .fetch_one(pool)
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn fire_dedupes_and_notifies_on_change() {
        let (pool, alerts, _) = setup().await;
        let spec = AlertSpec::new("tls", 1, "tls:1", Severity::Warning, "Zertifikat läuft ab");
        let a = alerts.fire(spec.clone(), false).await.unwrap();
        let b = alerts.fire(spec.clone(), false).await.unwrap();
        assert_eq!(a, b);
        assert_eq!(deliveries(&pool).await, 1);

        let mut crit = spec.clone();
        crit.severity = Severity::Critical;
        alerts.fire(crit, false).await.unwrap();
        assert_eq!(deliveries(&pool).await, 2);

        assert!(alerts.resolve("tls:1").await.unwrap());
        assert!(!alerts.resolve("tls:1").await.unwrap());
        assert_eq!(deliveries(&pool).await, 3);

        // Neuer Alert mit gleichem Fingerprint nach dem Auflösen.
        let c = alerts.fire(spec, false).await.unwrap();
        assert_ne!(c, a);
    }

    #[tokio::test]
    async fn info_below_threshold_is_not_sent() {
        let (pool, alerts, _) = setup().await;
        alerts
            .fire(
                AlertSpec::new(
                    "updates",
                    "host",
                    "updates:security",
                    Severity::Info,
                    "Updates",
                ),
                false,
            )
            .await
            .unwrap();
        assert_eq!(deliveries(&pool).await, 0);
    }
}
