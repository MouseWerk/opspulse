//! Update- und Reboot-Radar.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PackageManager {
    Dnf,
    Apt,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingUpdate {
    pub name: String,
    pub arch: Option<String>,
    pub installed_version: Option<String>,
    pub available_version: String,
    pub repository: Option<String>,
    /// dnf: in `dnf updateinfo --security` enthalten.
    /// apt: stammt aus einer `-security`-Suite.
    pub security: bool,
    /// Errata-/Advisory-ID, z. B. `RHSA-2026:1234` (nur dnf).
    pub advisory: Option<String>,
    /// `Critical`, `Important`, `Moderate`, `Low` (nur dnf).
    pub severity: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RebootReason {
    /// Neuerer Kernel installiert als der laufende.
    NewerKernel { running: String, installed: String },
    /// Debian/Ubuntu: `/var/run/reboot-required` existiert.
    RebootRequiredFlag,
    /// RHEL-Familie: `dnf needs-restarting -r` meldet Kernpakete
    /// (glibc, systemd, linux-firmware, ...).
    CorePackagesUpdated { packages: Vec<String> },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RebootStatus {
    pub required: bool,
    pub reasons: Vec<RebootReason>,
    pub running_kernel: String,
    /// Debian/Ubuntu: Inhalt von `/var/run/reboot-required.pkgs`.
    pub triggering_packages: Vec<String>,
    pub checked_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateReport {
    pub manager: PackageManager,
    pub checked_at: DateTime<Utc>,
    /// Ob der Agent vor der Prüfung die Paketlisten aktualisiert hat
    /// (`dnf makecache` / `apt-get update`).
    pub metadata_refreshed: bool,
    pub updates: Vec<PendingUpdate>,
    pub security_count: u32,
    pub reboot: RebootStatus,
}
