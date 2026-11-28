//! Caddy: Status, Konfigurationsdatei, Prüfung, Anwenden, Zertifikate.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::model::systemd::ActiveState;
use crate::names::Sha256Hex;

/// Größte Caddyfile, die der Agent annimmt (2 MiB).
pub const MAX_CADDYFILE_BYTES: usize = 2 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CaddyStatus {
    pub installed: bool,
    pub version: Option<String>,
    pub service_state: Option<ActiveState>,
    /// Admin-API auf `localhost:2019` antwortet.
    pub admin_api_reachable: bool,
    /// Pfad, den der Agent verwaltet (aus seiner Konfiguration).
    pub caddyfile_path: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CaddyConfigFile {
    pub path: String,
    pub content: String,
    pub sha256: Sha256Hex,
    pub modified_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CaddyValidation {
    pub valid: bool,
    /// Zusammengeführte Ausgabe von `caddy validate` (stdout und stderr),
    /// auf 64 KiB gekürzt.
    pub output: String,
    /// Warnungen, die Caddy auch bei gültiger Konfiguration meldet
    /// (z. B. nicht formatierte Datei).
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReloadMethod {
    /// `POST /load` an die Admin-API mit der adaptierten Konfiguration.
    AdminApi,
    /// `ReloadUnit` von `caddy.service` über D-Bus.
    Systemd,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CaddyApplyResult {
    pub previous_sha256: Option<Sha256Hex>,
    pub new_sha256: Sha256Hex,
    pub validation: CaddyValidation,
    pub reload_method: ReloadMethod,
    pub applied_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CertificateIssuerKind {
    Acme,
    Internal,
    Other,
}

/// Ein Zertifikat aus Caddys Speicher (`.../caddy/certificates/`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManagedCertificate {
    pub subjects: Vec<String>,
    pub issuer: String,
    pub issuer_kind: CertificateIssuerKind,
    pub not_before: DateTime<Utc>,
    pub not_after: DateTime<Utc>,
    pub serial_hex: String,
    pub storage_path: String,
}
