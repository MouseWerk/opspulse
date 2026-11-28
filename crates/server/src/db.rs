//! SQLite-Pool, Migrationen und Zeitstempel.
//!
//! Zeitstempel stehen als TEXT im festen Format `YYYY-MM-DDTHH:MM:SS.sssZ`
//! in der Datenbank. Das Format ist lexikografisch sortierbar, deshalb
//! vergleichen die Abfragen Zeitstempel direkt als Text. Beim Schreiben immer
//! [`ts`] bzw. [`now`] verwenden, nie `DateTime` direkt binden (sqlx würde
//! `+00:00` statt `Z` schreiben und die Sortierung brechen).

use std::path::Path;
use std::str::FromStr;
use std::time::Duration;

use chrono::{DateTime, SecondsFormat, Utc};
use sqlx::SqlitePool;
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous};

pub type Db = SqlitePool;

pub static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("./migrations");

pub async fn connect(path: &Path) -> anyhow::Result<Db> {
    let options = SqliteConnectOptions::from_str(&format!("sqlite://{}", path.display()))?
        .create_if_missing(true)
        .journal_mode(SqliteJournalMode::Wal)
        .synchronous(SqliteSynchronous::Normal)
        .foreign_keys(true)
        .busy_timeout(Duration::from_secs(10))
        .pragma("temp_store", "memory");

    let pool = SqlitePoolOptions::new()
        .max_connections(8)
        .min_connections(1)
        .acquire_timeout(Duration::from_secs(15))
        .connect_with(options)
        .await?;

    MIGRATOR.run(&pool).await?;
    Ok(pool)
}

/// Formatiert einen Zeitpunkt im Datenbankformat.
pub fn ts(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(SecondsFormat::Millis, true)
}

pub fn now() -> String {
    ts(Utc::now())
}

/// Liest einen Zeitstempel aus der Datenbank.
pub fn parse_ts(s: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(s)
        .ok()
        .map(|d| d.with_timezone(&Utc))
}

#[cfg(test)]
pub async fn test_pool() -> Db {
    let options = SqliteConnectOptions::from_str("sqlite::memory:")
        .expect("valid in-memory url")
        .foreign_keys(true);
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(options)
        .await
        .expect("in-memory database");
    MIGRATOR.run(&pool).await.expect("migrations apply");
    pool
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamp_format_matches_sql_default() {
        let t = DateTime::parse_from_rfc3339("2026-11-28T10:15:00.5+00:00")
            .unwrap()
            .with_timezone(&Utc);
        assert_eq!(ts(t), "2026-11-28T10:15:00.500Z");
        assert_eq!(parse_ts("2026-11-28T10:15:00.500Z"), Some(t));
    }

    #[tokio::test]
    async fn sql_default_uses_same_format() {
        let pool = test_pool().await;
        let v: String = sqlx::query_scalar("SELECT strftime('%Y-%m-%dT%H:%M:%fZ', 'now')")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(v.len(), 24);
        assert!(parse_ts(&v).is_some());
    }
}
