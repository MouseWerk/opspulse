//! Config-Drift: Hashes und Inhalte überwachter Dateien.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::names::{AbsolutePath, Sha256Hex};

/// Höchstzahl Pfade pro `HashFiles`-Anfrage.
pub const MAX_HASH_PATHS: usize = 256;

/// Größte Datei, deren Inhalt der Agent zurückgibt (1 MiB).
pub const MAX_FILE_CONTENT_BYTES: u32 = 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileMetadata {
    pub size_bytes: u64,
    pub modified_at: Option<DateTime<Utc>>,
    /// Unix-Rechte, z. B. `0o644`.
    pub mode: u32,
    pub uid: u32,
    pub gid: u32,
    /// SELinux-Kontext (`security.selinux`), falls vorhanden.
    pub selinux_context: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum FileHashOutcome {
    Present {
        sha256: Sha256Hex,
        metadata: FileMetadata,
    },
    Missing,
    /// Pfad liegt außerhalb der Allowlist des Agents.
    NotAllowed,
    /// Kein reguläres File (Verzeichnis, Socket, Symlink, ...).
    NotRegularFile,
    Error {
        message: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileHashResult {
    pub path: AbsolutePath,
    pub outcome: FileHashOutcome,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "text", rename_all = "snake_case")]
pub enum FileBody {
    /// Gültiges UTF-8.
    Text(String),
    Binary,
    TooLarge,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileContent {
    pub path: AbsolutePath,
    pub sha256: Sha256Hex,
    pub metadata: FileMetadata,
    pub body: FileBody,
}
