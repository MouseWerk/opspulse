//! Fehlertypen der IPC-Grenze.

use serde::{Deserialize, Serialize};

/// Ein Bezeichner hat seine Validierung nicht bestanden.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("invalid {kind}: {reason}")]
pub struct NameError {
    pub kind: &'static str,
    pub reason: String,
}

impl NameError {
    pub(crate) fn new(kind: &'static str, reason: impl Into<String>) -> Self {
        Self {
            kind,
            reason: reason.into(),
        }
    }
}

/// Fehler beim Lesen oder Schreiben eines Frames.
#[derive(Debug, thiserror::Error)]
pub enum CodecError {
    #[error("i/o error on agent socket: {0}")]
    Io(#[from] std::io::Error),
    #[error("frame of {len} bytes exceeds the limit of {max} bytes")]
    FrameTooLarge { len: usize, max: usize },
    #[error("connection closed in the middle of a frame")]
    UnexpectedEof,
    #[error("malformed frame: {0}")]
    Json(#[from] serde_json::Error),
}

/// Maschinenlesbare Fehlerklasse einer Agent-Antwort.
///
/// Der Server bildet sie auf HTTP-Statuscodes ab, deshalb sind die Klassen
/// grob gehalten. Details stehen in [`AgentError::message`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentErrorCode {
    /// Protokollversion passt nicht.
    VersionMismatch,
    /// Anfrage ist syntaktisch gültig, aber inhaltlich unzulässig.
    InvalidRequest,
    /// Aufrufer oder Ziel ist nicht freigegeben (Peer-UID, Pfad-Allowlist, Unit-Allowlist).
    Forbidden,
    NotFound,
    /// Optimistische Sperre verletzt: die Datei wurde seit dem Lesen geändert.
    Conflict,
    /// Konfiguration wurde von der Prüfung abgelehnt (z. B. `caddy validate`).
    ValidationFailed,
    /// Funktion auf diesem Host nicht vorhanden (kein firewalld, kein SELinux, ...).
    Unsupported,
    /// Ein aufgerufenes Programm endete mit Fehler.
    CommandFailed,
    Timeout,
    PayloadTooLarge,
    /// Agent ist ausgelastet (Limit gleichzeitiger Verbindungen oder Streams).
    Busy,
    Internal,
    /// Code eines neueren Agents, den diese Version nicht kennt.
    #[serde(other)]
    Unknown,
}

/// Fehlerantwort des Agents.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, thiserror::Error)]
#[error("{code:?}: {message}")]
pub struct AgentError {
    pub code: AgentErrorCode,
    pub message: String,
    /// Strukturierte Zusatzinfos, z. B. die Ausgabe von `caddy validate`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub details: Option<serde_json::Value>,
}

impl AgentError {
    pub fn new(code: AgentErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            details: None,
        }
    }

    pub fn with_details(mut self, details: serde_json::Value) -> Self {
        self.details = Some(details);
        self
    }
}
