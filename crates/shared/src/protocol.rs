//! Nachrichten zwischen `opspulse-server` und `opspulse-agent`.
//!
//! # Ablauf auf einer Verbindung
//!
//! 1. Der Server schreibt einen [`RequestEnvelope`].
//! 2. Einfache Anfrage: der Agent antwortet mit genau einem
//!    [`ResponseFrame::Reply`].
//! 3. Stream-Anfrage ([`AgentRequest::is_streaming`]): der Agent schreibt
//!    beliebig viele [`ResponseFrame::StreamItem`] und zum Schluss genau ein
//!    [`ResponseFrame::StreamEnd`]. Der Server beendet einen Stream, indem
//!    er die Verbindung schließt.
//!
//! Pro Verbindung ist höchstens eine Anfrage gleichzeitig offen. Nach einer
//! einfachen Antwort darf dieselbe Verbindung für die nächste Anfrage
//! verwendet werden. Für parallele Aufrufe öffnet der Server mehrere
//! Verbindungen.
//!
//! # Sicherheit
//!
//! Der Agent prüft vor jeder Anfrage die Peer-UID (`SO_PEERCRED`) gegen
//! seine Konfiguration. Jede Anfrage ist ein geschlossener Fall mit
//! typisierten Feldern; es gibt keinen Weg, einen frei gewählten Befehl,
//! eine Shell-Zeile oder einen beliebigen Pfad zum Schreiben zu übergeben.
//! Pfade zum Lesen ([`AgentRequest::HashFiles`], [`AgentRequest::ReadFile`])
//! prüft der Agent gegen seine Allowlist.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::PROTOCOL_VERSION;
use crate::error::AgentError;
use crate::model::caddy::{
    CaddyApplyResult, CaddyConfigFile, CaddyStatus, CaddyValidation, ManagedCertificate,
};
use crate::model::drift::{FileContent, FileHashResult};
use crate::model::host::{HostInfo, HostMetrics, ListeningPort};
use crate::model::journal::{JournalEntry, JournalPage, JournalQuery};
use crate::model::packages::{RebootStatus, UpdateReport};
use crate::model::quadlet::{QuadletEntry, QuadletFile, QuadletWriteResult};
use crate::model::security::{FailedLogin, FirewallReport, LoginSession, SelinuxStatus};
use crate::model::systemd::{
    ListUnitsParams, UnitAction, UnitActionResult, UnitStatus, UnitSummary,
};
use crate::names::{AbsolutePath, QuadletFileName, Scope, Sha256Hex, UnitName};

/// Vom Server vergebene, pro Verbindung eindeutige Kennung.
pub type RequestId = u64;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RequestEnvelope {
    pub id: RequestId,
    pub protocol_version: u16,
    pub request: AgentRequest,
}

impl RequestEnvelope {
    pub fn new(id: RequestId, request: AgentRequest) -> Self {
        Self {
            id,
            protocol_version: PROTOCOL_VERSION,
            request,
        }
    }
}

/// Alle Operationen, die der Agent ausführt.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "method", content = "params", rename_all = "snake_case")]
pub enum AgentRequest {
    // --- Allgemein -------------------------------------------------------
    /// Lebenszeichen, liefert [`AgentResponse::Pong`].
    Ping,
    HostInfo,
    HostMetrics,
    ListeningPorts,

    // --- Systemd ---------------------------------------------------------
    ListUnits(ListUnitsParams),
    UnitStatus {
        scope: Scope,
        unit: UnitName,
    },
    /// Nur für Units auf der Allowlist des Agents.
    UnitAction {
        scope: Scope,
        unit: UnitName,
        action: UnitAction,
    },
    DaemonReload {
        scope: Scope,
    },

    // --- Journal ---------------------------------------------------------
    JournalQuery(JournalQuery),
    /// Stream: Rückblick laut `max_entries`, danach live.
    JournalFollow(JournalQuery),

    // --- Caddy -----------------------------------------------------------
    CaddyStatus,
    CaddyReadConfig,
    /// Prüft eine Caddyfile in einer temporären Datei, ohne sie anzuwenden.
    CaddyValidate {
        caddyfile: String,
    },
    /// Prüfen, atomar schreiben, neu laden. Schlägt der Reload fehl, stellt
    /// der Agent die vorige Datei wieder her.
    CaddyApply {
        caddyfile: String,
        /// Optimistische Sperre: Hash der Datei, auf der die Änderung beruht.
        /// `None` nur beim allerersten Anlegen.
        expected_current_sha256: Option<Sha256Hex>,
    },
    CaddyCertificates,

    // --- Pakete und Reboot ----------------------------------------------
    UpdateCheck {
        /// Paketlisten vorher aktualisieren (dauert, braucht Netz).
        refresh_metadata: bool,
    },
    RebootStatus,

    // --- Sicherheit ------------------------------------------------------
    FirewallStatus,
    SelinuxStatus,
    ActiveSessions,
    FailedLogins {
        since: DateTime<Utc>,
        limit: u32,
    },

    // --- Quadlets --------------------------------------------------------
    ListQuadlets {
        scope: Scope,
    },
    ReadQuadlet {
        scope: Scope,
        name: QuadletFileName,
    },
    WriteQuadlet {
        scope: Scope,
        name: QuadletFileName,
        content: String,
        /// `None` legt eine neue Datei an und schlägt fehl, wenn sie existiert.
        expected_sha256: Option<Sha256Hex>,
        daemon_reload: bool,
    },
    DeleteQuadlet {
        scope: Scope,
        name: QuadletFileName,
        expected_sha256: Sha256Hex,
        daemon_reload: bool,
    },

    // --- Config-Drift ----------------------------------------------------
    HashFiles {
        paths: Vec<AbsolutePath>,
    },
    ReadFile {
        path: AbsolutePath,
        max_bytes: u32,
    },
}

impl AgentRequest {
    /// Methodenname für Logs, Metriken und das Audit-Log.
    pub fn method(&self) -> &'static str {
        match self {
            Self::Ping => "ping",
            Self::HostInfo => "host_info",
            Self::HostMetrics => "host_metrics",
            Self::ListeningPorts => "listening_ports",
            Self::ListUnits(_) => "list_units",
            Self::UnitStatus { .. } => "unit_status",
            Self::UnitAction { .. } => "unit_action",
            Self::DaemonReload { .. } => "daemon_reload",
            Self::JournalQuery(_) => "journal_query",
            Self::JournalFollow(_) => "journal_follow",
            Self::CaddyStatus => "caddy_status",
            Self::CaddyReadConfig => "caddy_read_config",
            Self::CaddyValidate { .. } => "caddy_validate",
            Self::CaddyApply { .. } => "caddy_apply",
            Self::CaddyCertificates => "caddy_certificates",
            Self::UpdateCheck { .. } => "update_check",
            Self::RebootStatus => "reboot_status",
            Self::FirewallStatus => "firewall_status",
            Self::SelinuxStatus => "selinux_status",
            Self::ActiveSessions => "active_sessions",
            Self::FailedLogins { .. } => "failed_logins",
            Self::ListQuadlets { .. } => "list_quadlets",
            Self::ReadQuadlet { .. } => "read_quadlet",
            Self::WriteQuadlet { .. } => "write_quadlet",
            Self::DeleteQuadlet { .. } => "delete_quadlet",
            Self::HashFiles { .. } => "hash_files",
            Self::ReadFile { .. } => "read_file",
        }
    }

    /// Antwortet mit einem Stream statt einer einzelnen Antwort.
    pub fn is_streaming(&self) -> bool {
        matches!(self, Self::JournalFollow(_))
    }

    /// Verändert den Host. Solche Anfragen schreibt der Server ins
    /// Audit-Log und erlaubt sie nur Rollen mit Schreibrecht.
    pub fn is_mutating(&self) -> bool {
        matches!(
            self,
            Self::UnitAction { .. }
                | Self::DaemonReload { .. }
                | Self::CaddyApply { .. }
                | Self::WriteQuadlet { .. }
                | Self::DeleteQuadlet { .. }
        )
    }
}

/// Erfolgreiche Antwort. Die Variante passt immer zur Anfrage; die
/// Zuordnung steht neben jeder Variante.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "data", rename_all = "snake_case")]
pub enum AgentResponse {
    /// `Ping`
    Pong {
        agent_version: String,
        protocol_version: u16,
    },
    /// `HostInfo`
    HostInfo(HostInfo),
    /// `HostMetrics`
    HostMetrics(HostMetrics),
    /// `ListeningPorts`
    ListeningPorts(Vec<ListeningPort>),
    /// `ListUnits`
    Units(Vec<UnitSummary>),
    /// `UnitStatus`
    UnitStatus(UnitStatus),
    /// `UnitAction`
    UnitActionStarted(UnitActionResult),
    /// `DaemonReload`, `DeleteQuadlet`
    Done,
    /// `JournalQuery`
    Journal(JournalPage),
    /// `CaddyStatus`
    CaddyStatus(CaddyStatus),
    /// `CaddyReadConfig`
    CaddyConfig(CaddyConfigFile),
    /// `CaddyValidate`
    CaddyValidation(CaddyValidation),
    /// `CaddyApply`
    CaddyApplied(CaddyApplyResult),
    /// `CaddyCertificates`
    CaddyCertificates(Vec<ManagedCertificate>),
    /// `UpdateCheck`
    Updates(UpdateReport),
    /// `RebootStatus`
    Reboot(RebootStatus),
    /// `FirewallStatus`
    Firewall(FirewallReport),
    /// `SelinuxStatus`
    Selinux(SelinuxStatus),
    /// `ActiveSessions`
    Sessions(Vec<LoginSession>),
    /// `FailedLogins`
    FailedLogins(Vec<FailedLogin>),
    /// `ListQuadlets`
    Quadlets(Vec<QuadletEntry>),
    /// `ReadQuadlet`
    Quadlet(QuadletFile),
    /// `WriteQuadlet`
    QuadletWritten(QuadletWriteResult),
    /// `HashFiles`
    FileHashes(Vec<FileHashResult>),
    /// `ReadFile`
    FileContent(FileContent),
}

impl AgentResponse {
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Pong { .. } => "pong",
            Self::HostInfo(_) => "host_info",
            Self::HostMetrics(_) => "host_metrics",
            Self::ListeningPorts(_) => "listening_ports",
            Self::Units(_) => "units",
            Self::UnitStatus(_) => "unit_status",
            Self::UnitActionStarted(_) => "unit_action_started",
            Self::Done => "done",
            Self::Journal(_) => "journal",
            Self::CaddyStatus(_) => "caddy_status",
            Self::CaddyConfig(_) => "caddy_config",
            Self::CaddyValidation(_) => "caddy_validation",
            Self::CaddyApplied(_) => "caddy_applied",
            Self::CaddyCertificates(_) => "caddy_certificates",
            Self::Updates(_) => "updates",
            Self::Reboot(_) => "reboot",
            Self::Firewall(_) => "firewall",
            Self::Selinux(_) => "selinux",
            Self::Sessions(_) => "sessions",
            Self::FailedLogins(_) => "failed_logins",
            Self::Quadlets(_) => "quadlets",
            Self::Quadlet(_) => "quadlet",
            Self::QuadletWritten(_) => "quadlet_written",
            Self::FileHashes(_) => "file_hashes",
            Self::FileContent(_) => "file_content",
        }
    }
}

/// Ergebnis einer einfachen Anfrage.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", content = "body", rename_all = "snake_case")]
pub enum Outcome {
    Ok(AgentResponse),
    Err(AgentError),
}

impl From<Result<AgentResponse, AgentError>> for Outcome {
    fn from(r: Result<AgentResponse, AgentError>) -> Self {
        match r {
            Ok(v) => Self::Ok(v),
            Err(e) => Self::Err(e),
        }
    }
}

impl From<Outcome> for Result<AgentResponse, AgentError> {
    fn from(o: Outcome) -> Self {
        match o {
            Outcome::Ok(v) => Ok(v),
            Outcome::Err(e) => Err(e),
        }
    }
}

/// Element eines Streams.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "data", rename_all = "snake_case")]
pub enum StreamItem {
    JournalEntry(JournalEntry),
    /// Der Agent konnte nicht schnell genug schreiben und hat Einträge
    /// verworfen. Der Server zeigt eine Lücke an.
    Lagged {
        skipped: u64,
    },
}

/// Ein Frame vom Agent an den Server.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ResponseFrame {
    Reply {
        id: RequestId,
        outcome: Outcome,
    },
    StreamItem {
        id: RequestId,
        item: StreamItem,
    },
    /// Letzter Frame eines Streams. `error` ist gesetzt, wenn der Stream
    /// nicht regulär endete.
    StreamEnd {
        id: RequestId,
        error: Option<AgentError>,
    },
}

impl ResponseFrame {
    pub fn id(&self) -> RequestId {
        match self {
            Self::Reply { id, .. } | Self::StreamItem { id, .. } | Self::StreamEnd { id, .. } => {
                *id
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::AgentErrorCode;
    use crate::names::LinuxUserName;

    #[test]
    fn request_wire_format_is_stable() {
        let env = RequestEnvelope::new(
            3,
            AgentRequest::UnitAction {
                scope: Scope::User {
                    user: LinuxUserName::parse("ops").unwrap(),
                },
                unit: UnitName::parse("web.service").unwrap(),
                action: UnitAction::Restart,
            },
        );
        let json = serde_json::to_value(&env).unwrap();
        assert_eq!(
            json,
            serde_json::json!({
                "id": 3,
                "protocol_version": PROTOCOL_VERSION,
                "request": {
                    "method": "unit_action",
                    "params": {
                        "scope": { "kind": "user", "user": "ops" },
                        "unit": "web.service",
                        "action": "restart"
                    }
                }
            })
        );
        let back: RequestEnvelope = serde_json::from_value(json).unwrap();
        assert_eq!(back, env);
        assert!(back.request.is_mutating());
    }

    #[test]
    fn unit_only_requests_serialize_without_params() {
        let json = serde_json::to_value(AgentRequest::Ping).unwrap();
        assert_eq!(json, serde_json::json!({ "method": "ping" }));
    }

    #[test]
    fn invalid_names_are_rejected_at_the_boundary() {
        let raw = serde_json::json!({
            "id": 1,
            "protocol_version": PROTOCOL_VERSION,
            "request": {
                "method": "unit_action",
                "params": {
                    "scope": { "kind": "system" },
                    "unit": "../../bin/sh.service",
                    "action": "start"
                }
            }
        });
        assert!(serde_json::from_value::<RequestEnvelope>(raw).is_err());

        let raw = serde_json::json!({
            "id": 1,
            "protocol_version": PROTOCOL_VERSION,
            "request": { "method": "read_file", "params": { "path": "/etc/../shadow", "max_bytes": 10 } }
        });
        assert!(serde_json::from_value::<RequestEnvelope>(raw).is_err());
    }

    #[test]
    fn unknown_methods_are_rejected() {
        let raw = serde_json::json!({
            "id": 1,
            "protocol_version": PROTOCOL_VERSION,
            "request": { "method": "exec", "params": { "cmd": "id" } }
        });
        assert!(serde_json::from_value::<RequestEnvelope>(raw).is_err());
    }

    #[test]
    fn response_frames_roundtrip() {
        let frames = [
            ResponseFrame::Reply {
                id: 1,
                outcome: Outcome::Ok(AgentResponse::Pong {
                    agent_version: "0.1.0".into(),
                    protocol_version: PROTOCOL_VERSION,
                }),
            },
            ResponseFrame::Reply {
                id: 2,
                outcome: Outcome::Err(AgentError::new(
                    AgentErrorCode::Forbidden,
                    "unit not allowed",
                )),
            },
            ResponseFrame::StreamItem {
                id: 3,
                item: StreamItem::Lagged { skipped: 12 },
            },
            ResponseFrame::StreamEnd { id: 3, error: None },
        ];
        for f in frames {
            let s = serde_json::to_string(&f).unwrap();
            let back: ResponseFrame = serde_json::from_str(&s).unwrap();
            assert_eq!(back, f);
        }
    }

    #[test]
    fn unknown_error_codes_from_newer_agents_degrade() {
        let e: AgentError =
            serde_json::from_str(r#"{"code":"quota_exceeded","message":"x"}"#).unwrap();
        assert_eq!(e.code, AgentErrorCode::Unknown);
    }

    #[test]
    fn streaming_flag() {
        use crate::model::journal::JournalQuery;
        let q = JournalQuery {
            scope: Scope::System,
            units: vec![],
            since: None,
            until: None,
            after_cursor: None,
            max_priority: None,
            contains: None,
            max_entries: 100,
        };
        assert!(q.check_limits().is_ok());
        assert!(AgentRequest::JournalFollow(q.clone()).is_streaming());
        assert!(!AgentRequest::JournalQuery(q).is_streaming());
    }
}
