//! Host-Identität, Fähigkeiten und Telemetrie.

use std::collections::HashMap;
use std::path::Path;

use chrono::{DateTime, Utc};
use opspulse_shared::PROTOCOL_VERSION;
use opspulse_shared::model::host::{
    CpuMetrics, DiskUsage, DistroFamily, DistroInfo, HostCapabilities, HostInfo, HostMetrics,
    LoadAverage, MemoryMetrics, NetworkInterfaceIo,
};
use sysinfo::{Disks, MINIMUM_CPU_UPDATE_INTERVAL, Networks, System};

use crate::config::Config;
use crate::error::{Error, Result};
use crate::exec;

pub const AGENT_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Parst `/etc/os-release` (Shell-artige `KEY=value`-Zeilen).
pub fn parse_os_release(text: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        map.insert(key.trim().to_string(), unquote(value.trim()));
    }
    map
}

fn unquote(v: &str) -> String {
    let inner = if v.len() >= 2
        && ((v.starts_with('"') && v.ends_with('"')) || (v.starts_with('\'') && v.ends_with('\'')))
    {
        &v[1..v.len() - 1]
    } else {
        return v.to_string();
    };
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some(n @ ('"' | '\\' | '$' | '`')) => out.push(n),
                Some(n) => {
                    out.push('\\');
                    out.push(n);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Baut `DistroInfo` aus dem Text von `/etc/os-release`.
pub fn distro_from_os_release(text: &str, kernel_release: &str, arch: &str) -> DistroInfo {
    let m = parse_os_release(text);
    let get = |k: &str| m.get(k).cloned().filter(|v| !v.is_empty());
    let id = get("ID").unwrap_or_else(|| "linux".into());
    let id_like: Vec<String> = get("ID_LIKE")
        .map(|v| v.split_whitespace().map(str::to_string).collect())
        .unwrap_or_default();
    let name = get("NAME").unwrap_or_else(|| id.clone());
    DistroInfo {
        family: DistroFamily::from_os_release(&id, &id_like),
        pretty_name: get("PRETTY_NAME").unwrap_or_else(|| name.clone()),
        version_id: get("VERSION_ID"),
        id,
        id_like,
        name,
        kernel_release: kernel_release.to_string(),
        architecture: arch.to_string(),
    }
}

pub fn read_os_release() -> String {
    std::fs::read_to_string("/etc/os-release")
        .or_else(|_| std::fs::read_to_string("/usr/lib/os-release"))
        .unwrap_or_default()
}

pub fn kernel_release() -> String {
    std::fs::read_to_string("/proc/sys/kernel/osrelease")
        .map(|s| s.trim().to_string())
        .unwrap_or_default()
}

pub fn distro() -> DistroInfo {
    distro_from_os_release(
        &read_os_release(),
        &kernel_release(),
        std::env::consts::ARCH,
    )
}

pub fn family() -> DistroFamily {
    distro().family
}

pub fn hostname() -> String {
    std::fs::read_to_string("/proc/sys/kernel/hostname")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(System::host_name)
        .unwrap_or_else(|| "unknown".into())
}

pub fn capabilities(cfg: &Config) -> HostCapabilities {
    let has = |b: &str| exec::which(b).is_some();
    HostCapabilities {
        systemd: Path::new("/run/systemd/system").is_dir(),
        podman: has("podman"),
        caddy: has(&cfg.caddy.binary) || cfg.caddy.caddyfile_path.exists(),
        firewalld: has("firewall-cmd"),
        ufw: has("ufw"),
        nftables: has("nft"),
        selinux: Path::new("/sys/fs/selinux/enforce").exists(),
        dnf: has("dnf") || has("dnf5"),
        apt: has("apt-get"),
    }
}

pub async fn host_info(cfg: &Config) -> Result<HostInfo> {
    let cfg = cfg.clone();
    tokio::task::spawn_blocking(move || {
        let boot = System::boot_time();
        let boot_time = i64::try_from(boot)
            .ok()
            .and_then(|s| DateTime::from_timestamp(s, 0))
            .unwrap_or_default();
        HostInfo {
            hostname: hostname(),
            distro: distro(),
            agent_version: AGENT_VERSION.into(),
            protocol_version: PROTOCOL_VERSION,
            boot_time,
            uptime_secs: System::uptime(),
            capabilities: capabilities(&cfg),
            mutations_allowed: cfg.allow_mutations,
            unit_allowlist: cfg.unit_allowlist.clone(),
            quadlet_users: cfg.quadlet_users.clone(),
        }
    })
    .await
    .map_err(|e| Error::internal(format!("host info task failed: {e}")))
}

/// Mountpunkt -> nur lesbar, aus dem Format von `/proc/<pid>/mounts`.
/// Bei mehrfach eingehängten Punkten gilt der letzte (oberste) Eintrag.
fn host_read_only_mounts(text: &str) -> std::collections::HashMap<String, bool> {
    let mut out = std::collections::HashMap::new();
    for line in text.lines() {
        let mut f = line.split_whitespace();
        let (Some(_dev), Some(mnt), Some(_fs), Some(opts)) =
            (f.next(), f.next(), f.next(), f.next())
        else {
            continue;
        };
        let ro = opts.split(',').any(|o| o == "ro");
        out.insert(unescape_mount(mnt), ro);
    }
    out
}

/// `\040` usw. (Oktal-Escapes in /proc/mounts) auflösen.
fn unescape_mount(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\\'
            && i + 4 <= b.len()
            && (b'0'..=b'3').contains(&b[i + 1])
            && b[i + 2..i + 4].iter().all(|c| (b'0'..=b'7').contains(c))
        {
            let v = (b[i + 1] - b'0') * 64 + (b[i + 2] - b'0') * 8 + (b[i + 3] - b'0');
            out.push(v);
            i += 4;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Dateisystemtypen ohne Aussagekraft für die Plattenbelegung.
fn is_pseudo_fs(fs: &str) -> bool {
    matches!(
        fs,
        "tmpfs"
            | "devtmpfs"
            | "overlay"
            | "squashfs"
            | "proc"
            | "sysfs"
            | "cgroup"
            | "cgroup2"
            | "devpts"
            | "ramfs"
            | "efivarfs"
            | "fuse.portal"
            | "nsfs"
    )
}

pub async fn host_metrics() -> Result<HostMetrics> {
    tokio::task::spawn_blocking(|| {
        let mut sys = System::new();
        sys.refresh_cpu_usage();
        std::thread::sleep(MINIMUM_CPU_UPDATE_INTERVAL);
        sys.refresh_cpu_usage();
        sys.refresh_memory();

        let per_core: Vec<f32> = sys.cpus().iter().map(|c| c.cpu_usage()).collect();
        let load = System::load_average();

        let mut disks: Vec<DiskUsage> = Vec::new();
        // Schreibschutz aus Sicht des Hosts: Der Agent selbst läuft mit
        // ProtectSystem=strict, in seinem eigenen Mount-Namespace ist fast alles
        // nur lesbar. /proc/1/mounts zeigt den Namespace von PID 1.
        let host_ro = std::fs::read_to_string("/proc/1/mounts")
            .map(|t| host_read_only_mounts(&t))
            .unwrap_or_default();
        let list = Disks::new_with_refreshed_list();
        for d in &list {
            let fs_type = d.file_system().to_string_lossy().into_owned();
            let mount = d.mount_point().to_string_lossy().into_owned();
            if is_pseudo_fs(&fs_type) || disks.iter().any(|x| x.mount_point == mount) {
                continue;
            }
            // Mounts, die nur im Namespace des Agents existieren (Bind-Mounts der
            // systemd-Härtung wie /var/tmp oder ReadWritePaths), sind keine Platten des Hosts.
            if !host_ro.is_empty() && !host_ro.contains_key(&mount) {
                continue;
            }
            disks.push(DiskUsage {
                device: d.name().to_string_lossy().into_owned(),
                fs_type,
                total_bytes: d.total_space(),
                available_bytes: d.available_space(),
                read_only: host_ro
                    .get(&mount)
                    .copied()
                    .unwrap_or_else(|| d.is_read_only()),
                mount_point: mount,
            });
        }
        disks.sort_by(|a, b| a.mount_point.cmp(&b.mount_point));

        let mut network: Vec<NetworkInterfaceIo> = Networks::new_with_refreshed_list()
            .iter()
            .map(|(name, data)| NetworkInterfaceIo {
                interface: name.clone(),
                rx_bytes_total: data.total_received(),
                tx_bytes_total: data.total_transmitted(),
            })
            .collect();
        network.sort_by(|a, b| a.interface.cmp(&b.interface));

        HostMetrics {
            collected_at: Utc::now(),
            cpu: CpuMetrics {
                logical_cores: u32::try_from(per_core.len()).unwrap_or(u32::MAX),
                usage_percent: sys.global_cpu_usage(),
                per_core_percent: per_core,
                load_average: LoadAverage {
                    one: load.one,
                    five: load.five,
                    fifteen: load.fifteen,
                },
            },
            memory: MemoryMetrics {
                total_bytes: sys.total_memory(),
                used_bytes: sys.used_memory(),
                available_bytes: sys.available_memory(),
                swap_total_bytes: sys.total_swap(),
                swap_used_bytes: sys.used_swap(),
            },
            disks,
            network,
        }
    })
    .await
    .map_err(|e| Error::internal(format!("metrics task failed: {e}")))
}

#[cfg(test)]
pub(crate) mod fixtures {
    pub const ROCKY_9: &str = r#"NAME="Rocky Linux"
VERSION="9.5 (Blue Onyx)"
ID="rocky"
ID_LIKE="rhel centos fedora"
VERSION_ID="9.5"
PLATFORM_ID="platform:el9"
PRETTY_NAME="Rocky Linux 9.5 (Blue Onyx)"
ANSI_COLOR="0;32"
LOGO="fedora-logo-icon"
CPE_NAME="cpe:/o:rocky:rocky:9::baseos"
HOME_URL="https://rockylinux.org/"
VENDOR_NAME="RESF"
VENDOR_URL="https://resf.org/"
BUG_REPORT_URL="https://bugs.rockylinux.org/"
SUPPORT_END="2032-05-31"
ROCKY_SUPPORT_PRODUCT="Rocky-Linux-9"
ROCKY_SUPPORT_PRODUCT_VERSION="9.5"
REDHAT_SUPPORT_PRODUCT="Rocky Linux"
REDHAT_SUPPORT_PRODUCT_VERSION="9.5"
"#;
    pub const ALMA_9: &str = r#"NAME="AlmaLinux"
VERSION="9.5 (Teal Serval)"
ID="almalinux"
ID_LIKE="rhel centos fedora"
VERSION_ID="9.5"
PLATFORM_ID="platform:el9"
PRETTY_NAME="AlmaLinux 9.5 (Teal Serval)"
ANSI_COLOR="0;34"
LOGO="fedora-logo-icon"
CPE_NAME="cpe:/o:almalinux:almalinux:9::baseos"
HOME_URL="https://almalinux.org/"
DOCUMENTATION_URL="https://wiki.almalinux.org/"
BUG_REPORT_URL="https://bugs.almalinux.org/"

ALMALINUX_MANTISBT_PROJECT="AlmaLinux-9"
ALMALINUX_MANTISBT_PROJECT_VERSION="9.5"
REDHAT_SUPPORT_PRODUCT="AlmaLinux"
REDHAT_SUPPORT_PRODUCT_VERSION="9.5"
SUPPORT_END=2032-06-01
"#;
    pub const FEDORA_41: &str = r#"NAME="Fedora Linux"
VERSION="41 (Server Edition)"
RELEASE_TYPE=stable
ID=fedora
VERSION_ID=41
VERSION_CODENAME=""
PLATFORM_ID="platform:f41"
PRETTY_NAME="Fedora Linux 41 (Server Edition)"
ANSI_COLOR="0;38;2;60;110;180"
LOGO=fedora-logo-icon
CPE_NAME="cpe:/o:fedoraproject:fedora:41"
DEFAULT_HOSTNAME="fedora"
HOME_URL="https://fedoraproject.org/"
VARIANT="Server Edition"
VARIANT_ID=server
"#;
    pub const DEBIAN_13: &str = r#"PRETTY_NAME="Debian GNU/Linux 13 (trixie)"
NAME="Debian GNU/Linux"
VERSION_ID="13"
VERSION="13 (trixie)"
VERSION_CODENAME=trixie
DEBIAN_VERSION_FULL=13.0
ID=debian
HOME_URL="https://www.debian.org/"
SUPPORT_URL="https://www.debian.org/support"
BUG_REPORT_URL="https://bugs.debian.org/"
"#;
    pub const UBUNTU_2404: &str = r#"PRETTY_NAME="Ubuntu 24.04.1 LTS"
NAME="Ubuntu"
VERSION_ID="24.04"
VERSION="24.04.1 LTS (Noble Numbat)"
VERSION_CODENAME=noble
ID=ubuntu
ID_LIKE=debian
HOME_URL="https://www.ubuntu.com/"
SUPPORT_URL="https://help.ubuntu.com/"
BUG_REPORT_URL="https://bugs.launchpad.net/ubuntu/"
PRIVACY_POLICY_URL="https://www.ubuntu.com/legal/terms-and-policies/privacy-policy"
UBUNTU_CODENAME=noble
LOGO=ubuntu-logo
"#;
}

#[cfg(test)]
mod tests {
    #[test]
    fn host_mount_flags() {
        let t = "/dev/md2 / ext4 rw,relatime 0 0\n/dev/md1 /boot ext3 ro,relatime 0 0\n\
                 tmpfs /mnt/with\\040space tmpfs rw 0 0\n/dev/sdb1 /srv ext4 rw 0 0\n/dev/sdb1 /srv ext4 ro,bind 0 0\n";
        let m = super::host_read_only_mounts(t);
        assert_eq!(m.get("/"), Some(&false));
        assert_eq!(m.get("/boot"), Some(&true));
        assert_eq!(m.get("/mnt/with space"), Some(&false));
        assert_eq!(m.get("/srv"), Some(&true));
        assert_eq!(super::unescape_mount("a\\777b"), "a\\777b");
        assert_eq!(super::unescape_mount("a\\134b"), "a\\b");
    }

    use super::fixtures::*;
    use super::*;

    #[test]
    fn rocky_9() {
        let d = distro_from_os_release(ROCKY_9, "5.14.0-503.15.1.el9_5.x86_64", "x86_64");
        assert_eq!(d.id, "rocky");
        assert_eq!(d.id_like, vec!["rhel", "centos", "fedora"]);
        assert_eq!(d.pretty_name, "Rocky Linux 9.5 (Blue Onyx)");
        assert_eq!(d.version_id.as_deref(), Some("9.5"));
        assert_eq!(d.family, DistroFamily::RedHat);
        assert_eq!(d.kernel_release, "5.14.0-503.15.1.el9_5.x86_64");
    }

    #[test]
    fn alma_9_with_blank_line_and_unquoted_value() {
        let d = distro_from_os_release(ALMA_9, "", "x86_64");
        assert_eq!(d.id, "almalinux");
        assert_eq!(d.name, "AlmaLinux");
        assert_eq!(d.family, DistroFamily::RedHat);
    }

    #[test]
    fn fedora_has_no_id_like() {
        let d = distro_from_os_release(FEDORA_41, "", "aarch64");
        assert_eq!(d.id, "fedora");
        assert!(d.id_like.is_empty());
        assert_eq!(d.version_id.as_deref(), Some("41"));
        assert_eq!(d.family, DistroFamily::RedHat);
        assert_eq!(d.architecture, "aarch64");
    }

    #[test]
    fn debian_13() {
        let d = distro_from_os_release(DEBIAN_13, "6.12.57+deb13-amd64", "x86_64");
        assert_eq!(d.id, "debian");
        assert_eq!(d.pretty_name, "Debian GNU/Linux 13 (trixie)");
        assert_eq!(d.version_id.as_deref(), Some("13"));
        assert_eq!(d.family, DistroFamily::Debian);
    }

    #[test]
    fn ubuntu_2404() {
        let d = distro_from_os_release(UBUNTU_2404, "", "x86_64");
        assert_eq!(d.id, "ubuntu");
        assert_eq!(d.id_like, vec!["debian"]);
        assert_eq!(d.version_id.as_deref(), Some("24.04"));
        assert_eq!(d.family, DistroFamily::Debian);
    }

    #[test]
    fn quoting_and_escapes() {
        let m =
            parse_os_release("A=\"x \\\"y\\\" \\$z\"\nB='it works'\n# c\nC=plain\nbroken line\n");
        assert_eq!(m["A"], "x \"y\" $z");
        assert_eq!(m["B"], "it works");
        assert_eq!(m["C"], "plain");
        assert!(!m.contains_key("broken line"));
    }

    #[test]
    fn empty_os_release_degrades() {
        let d = distro_from_os_release("", "", "x86_64");
        assert_eq!(d.family, DistroFamily::Other);
        assert_eq!(d.id, "linux");
    }

    #[tokio::test]
    async fn metrics_are_plausible() {
        let m = host_metrics().await.unwrap();
        assert!(m.cpu.logical_cores >= 1);
        assert!(m.memory.total_bytes > 0);
        assert!(m.memory.available_bytes <= m.memory.total_bytes);
    }
}
