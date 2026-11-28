//! Journal-Abfragen und -Streams.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::names::{JournalCursor, Scope, UnitName};

/// Obergrenze für `JournalQuery::max_entries`.
pub const MAX_JOURNAL_ENTRIES: u32 = 5000;

/// Längste Suchzeichenkette für `JournalQuery::contains`.
pub const MAX_JOURNAL_FILTER_LEN: usize = 256;

/// Syslog-Priorität (0 = emerg .. 7 = debug).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyslogPriority {
    Emerg = 0,
    Alert = 1,
    Crit = 2,
    Err = 3,
    Warning = 4,
    Notice = 5,
    Info = 6,
    Debug = 7,
}

impl SyslogPriority {
    pub fn from_level(level: u8) -> Option<Self> {
        Some(match level {
            0 => Self::Emerg,
            1 => Self::Alert,
            2 => Self::Crit,
            3 => Self::Err,
            4 => Self::Warning,
            5 => Self::Notice,
            6 => Self::Info,
            7 => Self::Debug,
            _ => return None,
        })
    }

    pub fn level(self) -> u8 {
        self as u8
    }
}

/// Abfrage oder Stream-Abo auf das Journal.
///
/// Der Agent baut daraus ein festes Argument-Array für `journalctl`
/// (`--output=json`, `--unit=`, `--since=` ...). Freitext landet nie als
/// Argument, `contains` wird im Agent auf die geparsten Einträge angewendet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JournalQuery {
    pub scope: Scope,
    /// Leer: alle Units. Mehrere Units werden ODER-verknüpft.
    #[serde(default)]
    pub units: Vec<UnitName>,
    pub since: Option<DateTime<Utc>>,
    pub until: Option<DateTime<Utc>>,
    /// Nur Einträge nach diesem Cursor (für Paging und Wiederaufnahme).
    pub after_cursor: Option<JournalCursor>,
    /// Höchstpriorität, z. B. `Warning` liefert emerg..warning.
    pub max_priority: Option<SyslogPriority>,
    /// Groß-/Kleinschreibung ignorierende Teilzeichenkette im Text.
    pub contains: Option<String>,
    /// Bei Abfragen: höchstens so viele Einträge, die neuesten; mit
    /// `after_cursor` die ältesten nach dem Cursor (lückenloses Weiterblättern).
    /// Bei Streams: so viele Einträge Rückblick vor dem Live-Teil.
    pub max_entries: u32,
}

impl JournalQuery {
    /// Prüft die Grenzen, die sich nicht im Typ ausdrücken lassen.
    pub fn check_limits(&self) -> Result<(), String> {
        if self.max_entries == 0 || self.max_entries > MAX_JOURNAL_ENTRIES {
            return Err(format!(
                "max_entries must be between 1 and {MAX_JOURNAL_ENTRIES}"
            ));
        }
        if let Some(c) = &self.contains {
            if c.is_empty() || c.len() > MAX_JOURNAL_FILTER_LEN {
                return Err(format!(
                    "contains must be between 1 and {MAX_JOURNAL_FILTER_LEN} bytes"
                ));
            }
        }
        if let (Some(since), Some(until)) = (self.since, self.until) {
            if since > until {
                return Err("since must not be after until".into());
            }
        }
        if self.units.len() > 64 {
            return Err("at most 64 units per query".into());
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JournalEntry {
    pub cursor: JournalCursor,
    pub timestamp: DateTime<Utc>,
    pub priority: Option<SyslogPriority>,
    /// `_SYSTEMD_UNIT` bzw. `_SYSTEMD_USER_UNIT`.
    pub unit: Option<String>,
    /// `SYSLOG_IDENTIFIER`.
    pub identifier: Option<String>,
    pub pid: Option<u32>,
    /// `MESSAGE`, bei Binärdaten verlustbehaftet als UTF-8 dekodiert.
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JournalPage {
    pub entries: Vec<JournalEntry>,
    /// Cursor des letzten Eintrags, für die nächste Seite.
    pub last_cursor: Option<JournalCursor>,
    /// `true`, wenn `max_entries` gegriffen hat.
    pub truncated: bool,
}
