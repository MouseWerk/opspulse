//! Quadlet-Dateien lesen und schreiben.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::model::systemd::ActiveState;
use crate::names::{QuadletFileName, QuadletKind, Scope, Sha256Hex};

/// Größte Quadlet-Datei, die der Agent schreibt (256 KiB).
pub const MAX_QUADLET_BYTES: usize = 256 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuadletEntry {
    pub scope: Scope,
    pub name: QuadletFileName,
    pub kind: QuadletKind,
    pub path: String,
    pub size_bytes: u64,
    pub sha256: Sha256Hex,
    pub modified_at: Option<DateTime<Utc>>,
    /// Erzeugter Service, unter Berücksichtigung von `ServiceName=`.
    pub service_name: String,
    pub service_state: Option<ActiveState>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuadletFile {
    pub entry: QuadletEntry,
    pub content: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuadletWriteResult {
    pub path: String,
    pub previous_sha256: Option<Sha256Hex>,
    pub sha256: Sha256Hex,
    /// `systemctl daemon-reload` wurde ausgeführt.
    pub daemon_reloaded: bool,
    /// Meldungen des Quadlet-Generators (`/usr/libexec/podman/quadlet -dryrun`).
    pub generator_output: String,
}
