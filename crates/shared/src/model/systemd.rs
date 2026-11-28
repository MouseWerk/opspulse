//! Systemd-Units: Auflistung, Status, Steuerung.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::names::{Scope, UnitKind, UnitName};

/// Erlaubte Steueraktionen. Bewusst keine `enable`/`disable`/`mask`:
/// das ändert den Boot-Zustand und gehört in die Quadlet- bzw.
/// Konfigurationsverwaltung.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnitAction {
    Start,
    Stop,
    Restart,
    Reload,
}

impl UnitAction {
    /// Name der Methode am Interface `org.freedesktop.systemd1.Manager`.
    pub fn dbus_method(self) -> &'static str {
        match self {
            Self::Start => "StartUnit",
            Self::Stop => "StopUnit",
            Self::Restart => "RestartUnit",
            Self::Reload => "ReloadUnit",
        }
    }
}

/// `ActiveState` einer Unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActiveState {
    Active,
    Reloading,
    Inactive,
    Failed,
    Activating,
    Deactivating,
    Maintenance,
    Refreshing,
    #[serde(other)]
    Unknown,
}

impl ActiveState {
    pub fn from_systemd(s: &str) -> Self {
        match s {
            "active" => Self::Active,
            "reloading" => Self::Reloading,
            "inactive" => Self::Inactive,
            "failed" => Self::Failed,
            "activating" => Self::Activating,
            "deactivating" => Self::Deactivating,
            "maintenance" => Self::Maintenance,
            "refreshing" => Self::Refreshing,
            _ => Self::Unknown,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListUnitsParams {
    pub scope: Scope,
    /// Leer bedeutet: alle unterstützten Typen.
    #[serde(default)]
    pub kinds: Vec<UnitKind>,
    /// Wenn gesetzt, nur diese Units (auch wenn sie nicht geladen sind).
    #[serde(default)]
    pub names: Vec<UnitName>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnitSummary {
    pub name: String,
    pub description: String,
    /// `loaded`, `not-found`, `masked`, ...
    pub load_state: String,
    pub active_state: ActiveState,
    /// `running`, `exited`, `dead`, `waiting`, ...
    pub sub_state: String,
    /// `enabled`, `disabled`, `static`, `generated`, ... (`None`, wenn unbekannt).
    pub unit_file_state: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimerInfo {
    pub next_elapse: Option<DateTime<Utc>>,
    pub last_trigger: Option<DateTime<Utc>>,
    pub triggers_unit: Option<String>,
    pub persistent: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnitStatus {
    pub scope: Scope,
    pub summary: UnitSummary,
    pub main_pid: Option<u32>,
    pub active_enter_timestamp: Option<DateTime<Utc>>,
    pub memory_current_bytes: Option<u64>,
    pub cpu_usage_nsec: Option<u64>,
    pub tasks_current: Option<u64>,
    /// `NRestarts` (nur Services).
    pub restart_count: Option<u32>,
    /// `Result` (z. B. `success`, `exit-code`, `oom-kill`).
    pub result: Option<String>,
    pub fragment_path: Option<String>,
    /// `SourcePath`, bei Quadlets der Pfad der `.container`-Datei.
    pub source_path: Option<String>,
    pub timer: Option<TimerInfo>,
}

/// Rückmeldung einer Steueraktion: der Job-Pfad von systemd.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnitActionResult {
    pub unit: UnitName,
    pub action: UnitAction,
    pub job: String,
}
