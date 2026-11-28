//! Firewall, SELinux, Sitzungen und fehlgeschlagene Anmeldungen.

use std::net::IpAddr;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FirewallBackend {
    Firewalld,
    Ufw,
    Nftables,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FirewalldZone {
    pub name: String,
    pub active: bool,
    pub target: String,
    pub interfaces: Vec<String>,
    pub sources: Vec<String>,
    pub services: Vec<String>,
    /// `port/proto`, z. B. `443/tcp`.
    pub ports: Vec<String>,
    pub forward_ports: Vec<String>,
    pub rich_rules: Vec<String>,
    pub masquerade: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UfwRule {
    pub number: u32,
    pub to: String,
    pub action: String,
    pub from: String,
    pub ipv6: bool,
    pub comment: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NftChain {
    pub family: String,
    pub table: String,
    pub name: String,
    pub hook: Option<String>,
    pub priority: Option<i32>,
    pub policy: Option<String>,
    /// Regeln in der Textform von `nft list`.
    pub rules: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "backend", rename_all = "snake_case")]
pub enum FirewallDetail {
    Firewalld {
        default_zone: String,
        zones: Vec<FirewalldZone>,
    },
    Ufw {
        default_incoming: String,
        default_outgoing: String,
        default_routed: String,
        rules: Vec<UfwRule>,
    },
    Nftables {
        chains: Vec<NftChain>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FirewallBackendStatus {
    pub backend: FirewallBackend,
    pub installed: bool,
    pub active: bool,
    /// `None`, wenn nicht aktiv oder nicht lesbar (siehe `error`).
    pub detail: Option<FirewallDetail>,
    pub error: Option<String>,
}

/// Mehrere Backends können gleichzeitig vorhanden sein (firewalld und ufw
/// schreiben beide nach nftables). `primary` ist das Frontend, über das
/// Regeln gepflegt werden.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FirewallReport {
    pub primary: Option<FirewallBackend>,
    pub backends: Vec<FirewallBackendStatus>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SelinuxMode {
    Enforcing,
    Permissive,
    Disabled,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SelinuxStatus {
    /// Kernel unterstützt SELinux und `selinuxfs` ist eingehängt.
    pub supported: bool,
    pub current_mode: SelinuxMode,
    /// `SELINUX=` aus `/etc/selinux/config` (gilt nach dem nächsten Boot).
    pub config_mode: Option<SelinuxMode>,
    /// `SELINUXTYPE=`, z. B. `targeted`.
    pub policy: Option<String>,
    /// Paket `container-selinux` installiert.
    pub container_selinux: Option<bool>,
    /// AVC-Denials der letzten 24 Stunden aus dem Audit-Journal.
    pub recent_denials: Option<u32>,
}

/// Eine Sitzung aus `org.freedesktop.login1`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoginSession {
    pub id: String,
    pub user: String,
    pub uid: u32,
    pub tty: Option<String>,
    pub remote_host: Option<String>,
    /// PAM-Dienst, z. B. `sshd`.
    pub service: String,
    pub class: String,
    pub state: String,
    pub started_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthLogSource {
    Journal,
    /// RHEL-Familie.
    VarLogSecure,
    /// Debian/Ubuntu.
    VarLogAuthLog,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FailedLoginKind {
    InvalidUser,
    WrongPassword,
    PublicKeyRejected,
    PreauthDisconnect,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FailedLogin {
    pub timestamp: DateTime<Utc>,
    pub kind: FailedLoginKind,
    pub user: Option<String>,
    pub source_ip: Option<IpAddr>,
    pub source_port: Option<u16>,
    pub service: String,
    pub source: AuthLogSource,
    /// Ursprüngliche Logzeile (gekürzt auf 1 KiB).
    pub raw: String,
}
