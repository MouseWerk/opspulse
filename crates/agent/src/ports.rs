//! Lauschende Ports aus `/proc/net/{tcp,tcp6,udp,udp6}` samt Prozesszuordnung.

use std::collections::{HashMap, HashSet};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::os::unix::fs::MetadataExt;

use nix::unistd::{Uid, User};
use opspulse_shared::model::host::{ListeningPort, ProcessRef, TransportProtocol};

use crate::error::{Error, Result};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawSocket {
    pub protocol: TransportProtocol,
    pub address: IpAddr,
    pub port: u16,
    pub inode: u64,
}

fn parse_addr(hex: &str) -> Option<IpAddr> {
    match hex.len() {
        8 => {
            let v = u32::from_str_radix(hex, 16).ok()?;
            Some(IpAddr::V4(Ipv4Addr::from(v.to_ne_bytes())))
        }
        32 => {
            let mut bytes = [0u8; 16];
            for (i, chunk) in bytes.chunks_mut(4).enumerate() {
                let word = u32::from_str_radix(hex.get(i * 8..i * 8 + 8)?, 16).ok()?;
                chunk.copy_from_slice(&word.to_ne_bytes());
            }
            Some(IpAddr::V6(Ipv6Addr::from(bytes)))
        }
        _ => None,
    }
}

/// Parst den Inhalt einer `/proc/net/*`-Datei und behält nur lauschende
/// Sockets (TCP: Zustand `0A`; UDP: ungebundene Sockets mit lokalem Port).
pub fn parse_proc_net(text: &str, protocol: TransportProtocol) -> Vec<RawSocket> {
    let wanted_state = match protocol {
        TransportProtocol::Tcp => "0A",
        TransportProtocol::Udp => "07",
    };
    text.lines()
        .skip(1)
        .filter_map(|line| {
            let f: Vec<&str> = line.split_whitespace().collect();
            if f.len() < 10 || f[3] != wanted_state {
                return None;
            }
            let (addr, port) = f[1].rsplit_once(':')?;
            let port = u16::from_str_radix(port, 16).ok()?;
            if port == 0 {
                return None;
            }
            Some(RawSocket {
                protocol,
                address: parse_addr(addr)?,
                port,
                inode: f[9].parse().ok()?,
            })
        })
        .collect()
}

/// Leitet die Systemd-Unit aus dem Inhalt von `/proc/<pid>/cgroup` ab.
/// Bevorzugt wird die innerste `.service`, sonst der innerste `.scope`.
pub fn unit_from_cgroup(text: &str) -> Option<String> {
    let mut service = None;
    let mut scope = None;
    for line in text.lines() {
        let path = line.splitn(3, ':').nth(2)?;
        for comp in path.split('/') {
            if comp.ends_with(".service") {
                service = Some(comp.to_string());
            } else if comp.ends_with(".scope") {
                scope = Some(comp.to_string());
            }
        }
        if service.is_some() {
            break;
        }
    }
    service.or(scope)
}

fn process_ref(pid: u32) -> ProcessRef {
    let proc = format!("/proc/{pid}");
    let name = std::fs::read_to_string(format!("{proc}/comm"))
        .map(|s| s.trim().to_string())
        .unwrap_or_default();
    let user = std::fs::metadata(&proc)
        .ok()
        .and_then(|m| User::from_uid(Uid::from_raw(m.uid())).ok().flatten())
        .map(|u| u.name);
    let unit = std::fs::read_to_string(format!("{proc}/cgroup"))
        .ok()
        .and_then(|t| unit_from_cgroup(&t));
    ProcessRef {
        pid,
        name,
        user,
        unit,
    }
}

/// Ordnet Socket-Inodes den Prozessen zu, die sie halten (kleinste PID gewinnt).
fn map_inodes(inodes: &HashSet<u64>) -> HashMap<u64, ProcessRef> {
    let mut found: HashMap<u64, u32> = HashMap::new();
    let mut pids: Vec<u32> = std::fs::read_dir("/proc")
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().to_str()?.parse().ok())
        .collect();
    pids.sort_unstable();
    for pid in pids {
        let Ok(fds) = std::fs::read_dir(format!("/proc/{pid}/fd")) else {
            continue;
        };
        for fd in fds.flatten() {
            let Ok(target) = std::fs::read_link(fd.path()) else {
                continue;
            };
            let target = target.to_string_lossy();
            let Some(inode) = target
                .strip_prefix("socket:[")
                .and_then(|t| t.strip_suffix(']'))
                .and_then(|t| t.parse::<u64>().ok())
            else {
                continue;
            };
            if inodes.contains(&inode) {
                found.entry(inode).or_insert(pid);
            }
        }
        if found.len() == inodes.len() {
            break;
        }
    }
    let mut cache: HashMap<u32, ProcessRef> = HashMap::new();
    found
        .into_iter()
        .map(|(inode, pid)| {
            (
                inode,
                cache.entry(pid).or_insert_with(|| process_ref(pid)).clone(),
            )
        })
        .collect()
}

pub async fn listening_ports() -> Result<Vec<ListeningPort>> {
    tokio::task::spawn_blocking(|| {
        let mut sockets = Vec::new();
        for (file, proto) in [
            ("tcp", TransportProtocol::Tcp),
            ("tcp6", TransportProtocol::Tcp),
            ("udp", TransportProtocol::Udp),
            ("udp6", TransportProtocol::Udp),
        ] {
            // Fehlt IPv6, fehlt die Datei: kein Fehler.
            if let Ok(text) = std::fs::read_to_string(format!("/proc/net/{file}")) {
                sockets.extend(parse_proc_net(&text, proto));
            }
        }
        let inodes: HashSet<u64> = sockets.iter().map(|s| s.inode).collect();
        let procs = map_inodes(&inodes);
        let mut seen = HashSet::new();
        let mut out: Vec<ListeningPort> = sockets
            .into_iter()
            .filter(|s| seen.insert((s.protocol, s.address, s.port)))
            .map(|s| ListeningPort {
                protocol: s.protocol,
                address: s.address,
                port: s.port,
                process: procs.get(&s.inode).cloned(),
            })
            .collect();
        out.sort_by(|a, b| {
            (a.port, a.protocol as u8, a.address).cmp(&(b.port, b.protocol as u8, b.address))
        });
        out
    })
    .await
    .map_err(|e| Error::internal(format!("port scan task failed: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    const TCP: &str = "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode
   0: 0100007F:0035 00000000:0000 0A 00000000:00000000 00:00000000 00000000   101        0 18274 1 0000000000000000 100 0 0 10 0
   1: 00000000:0016 00000000:0000 0A 00000000:00000000 00:00000000 00000000     0        0 20511 1 0000000000000000 100 0 0 10 0
   2: 0F02000A:8F5C 22C2DE14:01BB 01 00000000:00000000 02:000A1B3C 00000000  1000        0 33102 2 0000000000000000 21 4 28 10 -1
   3: 0100007F:0CEA 00000000:0000 0A 00000000:00000000 00:00000000 00000000   111        0 19950 1 0000000000000000 100 0 0 10 0
";
    const TCP6: &str = "  sl  local_address                         remote_address                        st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode
   0: 00000000000000000000000000000000:0016 00000000000000000000000000000000:0000 0A 00000000:00000000 00:00000000 00000000     0        0 20513 1 0000000000000000 100 0 0 10 0
   1: 00000000000000000000000001000000:0CEA 00000000000000000000000000000000:0000 0A 00000000:00000000 00:00000000 00000000   111        0 19951 1 0000000000000000 100 0 0 10 0
   2: 0000000000000000FFFF00000100007F:1F90 00000000000000000000000000000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 41111 1 0000000000000000 100 0 0 10 0
";
    const UDP: &str = "   sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode ref pointer drops
  123: 00000000:0044 00000000:0000 07 00000000:00000000 00:00000000 00000000     0        0 17777 2 0000000000000000 0
  456: 0F02000A:E5C0 0802000A:0035 01 00000000:00000000 00:00000000 00000000  1000        0 55555 2 0000000000000000 0
";

    #[test]
    fn tcp_listeners() {
        let s = parse_proc_net(TCP, TransportProtocol::Tcp);
        assert_eq!(s.len(), 3);
        assert_eq!(s[0].address, "127.0.0.1".parse::<IpAddr>().unwrap());
        assert_eq!(s[0].port, 53);
        assert_eq!(s[0].inode, 18274);
        assert_eq!(s[1].address, "0.0.0.0".parse::<IpAddr>().unwrap());
        assert_eq!(s[1].port, 22);
        assert_eq!(s[2].port, 0x0CEA);
    }

    #[test]
    fn tcp6_listeners() {
        let s = parse_proc_net(TCP6, TransportProtocol::Tcp);
        assert_eq!(s.len(), 3);
        assert_eq!(s[0].address, "::".parse::<IpAddr>().unwrap());
        assert_eq!(s[1].address, "::1".parse::<IpAddr>().unwrap());
        assert_eq!(s[2].address, "::ffff:127.0.0.1".parse::<IpAddr>().unwrap());
        assert_eq!(s[2].port, 8080);
    }

    #[test]
    fn udp_only_unconnected_sockets() {
        let s = parse_proc_net(UDP, TransportProtocol::Udp);
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].port, 68);
        assert_eq!(s[0].protocol, TransportProtocol::Udp);
    }

    #[test]
    fn garbage_is_ignored() {
        assert!(parse_proc_net("", TransportProtocol::Tcp).is_empty());
        assert!(parse_proc_net("h\nnot a socket line\n", TransportProtocol::Tcp).is_empty());
    }

    #[test]
    fn cgroup_units() {
        assert_eq!(
            unit_from_cgroup("0::/system.slice/caddy.service\n").as_deref(),
            Some("caddy.service")
        );
        assert_eq!(
            unit_from_cgroup(
                "0::/user.slice/user-1000.slice/user@1000.service/app.slice/podman-web.service/libpod-abc.scope\n"
            )
            .as_deref(),
            Some("podman-web.service")
        );
        assert_eq!(
            unit_from_cgroup("0::/user.slice/user-1000.slice/session-3.scope\n").as_deref(),
            Some("session-3.scope")
        );
        assert_eq!(unit_from_cgroup("0::/\n"), None);
    }

    #[tokio::test]
    async fn live_scan_runs() {
        // Muss auf jedem Host ohne Fehler durchlaufen, auch ohne Ergebnisse.
        let ports = listening_ports().await.unwrap();
        for p in ports {
            assert!(p.port > 0);
        }
    }
}
