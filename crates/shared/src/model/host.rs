//! Host-Identität, Telemetrie und offene Ports.

use std::net::IpAddr;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// Distributionsfamilie. Steuert Paketmanager, Auth-Log-Pfad und
/// Firewall-Erwartung.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DistroFamily {
    /// RHEL, Rocky Linux, AlmaLinux, Fedora, CentOS Stream, Oracle Linux.
    RedHat,
    /// Debian, Ubuntu und Ableger.
    Debian,
    Other,
}

impl DistroFamily {
    /// Bestimmt die Familie aus `ID` und `ID_LIKE` von `/etc/os-release`.
    pub fn from_os_release(id: &str, id_like: &[String]) -> Self {
        const RED_HAT: [&str; 7] = [
            "rhel",
            "fedora",
            "centos",
            "rocky",
            "almalinux",
            "ol",
            "redhat",
        ];
        const DEBIAN: [&str; 2] = ["debian", "ubuntu"];
        let candidates = std::iter::once(id).chain(id_like.iter().map(String::as_str));
        for c in candidates {
            if RED_HAT.contains(&c) {
                return Self::RedHat;
            }
            if DEBIAN.contains(&c) {
                return Self::Debian;
            }
        }
        Self::Other
    }
}

/// Werte aus `/etc/os-release` plus Kernel-Infos.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DistroInfo {
    pub id: String,
    pub id_like: Vec<String>,
    pub name: String,
    pub pretty_name: String,
    pub version_id: Option<String>,
    pub family: DistroFamily,
    pub kernel_release: String,
    pub architecture: String,
}

/// Welche Teilsysteme der Agent auf dem Host gefunden hat. Das Frontend
/// blendet danach Module ein oder aus.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostCapabilities {
    pub systemd: bool,
    pub podman: bool,
    pub caddy: bool,
    pub firewalld: bool,
    pub ufw: bool,
    pub nftables: bool,
    pub selinux: bool,
    pub dnf: bool,
    pub apt: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HostInfo {
    pub hostname: String,
    pub distro: DistroInfo,
    pub agent_version: String,
    pub protocol_version: u16,
    pub boot_time: DateTime<Utc>,
    pub uptime_secs: u64,
    pub capabilities: HostCapabilities,
    /// Verändernde Anfragen sind im Agent freigeschaltet (`allow_mutations`).
    #[serde(default)]
    pub mutations_allowed: bool,
    /// Glob-Muster der Units, die gesteuert werden dürfen.
    #[serde(default)]
    pub unit_allowlist: Vec<String>,
    /// Benutzer mit freigegebenem User-Scope (rootless Quadlets und Units).
    #[serde(default)]
    pub quadlet_users: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct LoadAverage {
    pub one: f64,
    pub five: f64,
    pub fifteen: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CpuMetrics {
    pub logical_cores: u32,
    /// Gesamtauslastung 0..=100.
    pub usage_percent: f32,
    pub per_core_percent: Vec<f32>,
    pub load_average: LoadAverage,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryMetrics {
    pub total_bytes: u64,
    pub used_bytes: u64,
    pub available_bytes: u64,
    pub swap_total_bytes: u64,
    pub swap_used_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiskUsage {
    pub mount_point: String,
    pub device: String,
    pub fs_type: String,
    pub total_bytes: u64,
    pub available_bytes: u64,
    pub read_only: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetworkInterfaceIo {
    pub interface: String,
    pub rx_bytes_total: u64,
    pub tx_bytes_total: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HostMetrics {
    pub collected_at: DateTime<Utc>,
    pub cpu: CpuMetrics,
    pub memory: MemoryMetrics,
    pub disks: Vec<DiskUsage>,
    pub network: Vec<NetworkInterfaceIo>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransportProtocol {
    Tcp,
    Udp,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProcessRef {
    pub pid: u32,
    pub name: String,
    pub user: Option<String>,
    /// Systemd-Unit, zu der der Prozess gehört (aus der cgroup).
    pub unit: Option<String>,
}

/// Ein lauschender Socket aus `/proc/net/{tcp,tcp6,udp,udp6}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListeningPort {
    pub protocol: TransportProtocol,
    pub address: IpAddr,
    pub port: u16,
    /// `None`, wenn der Socket keinem Prozess zuzuordnen ist
    /// (z. B. Kernel-Sockets oder Prozesse in fremden Namespaces).
    pub process: Option<ProcessRef>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distro_family_detection() {
        let v = |s: &[&str]| s.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert_eq!(
            DistroFamily::from_os_release("rocky", &v(&["rhel", "centos", "fedora"])),
            DistroFamily::RedHat
        );
        assert_eq!(
            DistroFamily::from_os_release("almalinux", &v(&["rhel"])),
            DistroFamily::RedHat
        );
        assert_eq!(
            DistroFamily::from_os_release("fedora", &[]),
            DistroFamily::RedHat
        );
        assert_eq!(
            DistroFamily::from_os_release("ubuntu", &v(&["debian"])),
            DistroFamily::Debian
        );
        assert_eq!(
            DistroFamily::from_os_release("linuxmint", &v(&["ubuntu", "debian"])),
            DistroFamily::Debian
        );
        assert_eq!(
            DistroFamily::from_os_release("arch", &[]),
            DistroFamily::Other
        );
    }
}
