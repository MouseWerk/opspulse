//! Gemeinsame Typen von `opspulse-server` und `opspulse-agent`.
//!
//! Die Grenze zwischen dem Server (Container, unprivilegiert) und dem Agent
//! (Host, privilegiert) ist die wichtigste Sicherheitsgrenze von OpsPulse.
//! Über sie gehen nur die typisierten Nachrichten aus [`protocol`]. Es gibt
//! keine Variante, die einen freien Befehl oder eine Shell-Zeile trägt.
//! Bezeichner wie Unit-Namen, Benutzernamen oder Pfade sind Newtypes aus
//! [`names`], die ihre Regeln schon beim Deserialisieren prüfen.
//!
//! Transport: ein Unix Domain Socket, Nachrichten als JSON mit 4-Byte-
//! Längenpräfix (siehe [`codec`]).

// Nachrichten werden einmal gebaut und sofort serialisiert. Große Varianten
// zu boxen brächte nur Rauschen in jede Match-Stelle.
#![allow(clippy::large_enum_variant)]

pub mod codec;
pub mod error;
pub mod model;
pub mod names;
pub mod protocol;

pub use error::{AgentError, AgentErrorCode, CodecError, NameError};
pub use protocol::{
    AgentRequest, AgentResponse, Outcome, RequestEnvelope, RequestId, ResponseFrame, StreamItem,
};

/// Version des IPC-Protokolls. Wird bei jeder inkompatiblen Änderung erhöht.
/// Der Agent lehnt Anfragen mit einer anderen Version ab.
pub const PROTOCOL_VERSION: u16 = 1;

/// Standardpfad des Agent-Sockets auf dem Host und im Server-Container.
pub const DEFAULT_AGENT_SOCKET: &str = "/run/opspulse/agent.sock";
