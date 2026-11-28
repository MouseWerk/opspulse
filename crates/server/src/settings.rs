//! Einstellungen, die Admins in der Oberfläche ändern können.

use serde::{Deserialize, Serialize};

use crate::db::{self, Db};

const KEY: &str = "general";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    /// Aufbewahrung von Telemetrie und Container-Beobachtungen.
    pub metrics_retention_days: u32,
    /// Aufbewahrung zugestellter Events, Pings, TLS-Prüfungen.
    pub history_retention_days: u32,
    /// Abstand der automatischen Update-Prüfung.
    pub update_check_hours: u32,
    pub disk_warn_percent: u8,
    pub disk_critical_percent: u8,
    pub container_alerts: bool,
    pub unit_alerts: bool,
    pub update_alerts: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            metrics_retention_days: 7,
            history_retention_days: 90,
            update_check_hours: 6,
            disk_warn_percent: 90,
            disk_critical_percent: 95,
            container_alerts: true,
            unit_alerts: true,
            update_alerts: true,
        }
    }
}

impl Settings {
    pub fn validate(&self) -> Result<(), String> {
        if !(1..=365).contains(&self.metrics_retention_days) {
            return Err("Telemetrie-Aufbewahrung: 1 bis 365 Tage.".into());
        }
        if !(1..=3650).contains(&self.history_retention_days) {
            return Err("Verlaufs-Aufbewahrung: 1 bis 3650 Tage.".into());
        }
        if !(1..=168).contains(&self.update_check_hours) {
            return Err("Update-Prüfung: alle 1 bis 168 Stunden.".into());
        }
        if !(50..=99).contains(&self.disk_warn_percent)
            || !(51..=100).contains(&self.disk_critical_percent)
            || self.disk_warn_percent >= self.disk_critical_percent
        {
            return Err(
                "Plattenschwellen: Warnung 50–99 %, kritisch darüber und höchstens 100 %.".into(),
            );
        }
        Ok(())
    }

    pub async fn load(db: &Db) -> Self {
        let raw: Option<String> = sqlx::query_scalar("SELECT value FROM settings WHERE key = ?")
            .bind(KEY)
            .fetch_optional(db)
            .await
            .ok()
            .flatten();
        raw.and_then(|r| serde_json::from_str(&r).ok())
            .unwrap_or_default()
    }

    pub async fn save(&self, db: &Db, user_id: Option<i64>) -> Result<(), sqlx::Error> {
        sqlx::query(
            "INSERT INTO settings (key, value, updated_at, updated_by_user_id) VALUES (?, ?, ?, ?)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at,
                updated_by_user_id = excluded.updated_by_user_id",
        )
        .bind(KEY)
        .bind(serde_json::to_string(self).unwrap_or_default())
        .bind(db::now())
        .bind(user_id)
        .execute(db)
        .await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn roundtrip_and_defaults() {
        let pool = db::test_pool().await;
        assert_eq!(Settings::load(&pool).await, Settings::default());
        let s = Settings {
            disk_warn_percent: 80,
            ..Default::default()
        };
        assert!(s.validate().is_ok());
        s.save(&pool, None).await.unwrap();
        assert_eq!(Settings::load(&pool).await.disk_warn_percent, 80);
        let bad = Settings {
            disk_warn_percent: 96,
            ..Default::default()
        };
        assert!(bad.validate().is_err());
    }
}
