//! Feste Testdaten. Zeitangaben liegen relativ zu „jetzt“, damit „vor 3 Std.“ und
//! „läuft in 12 Tagen ab“ in jedem Lauf gleich aussehen.
//!
//! Die Daten decken bewusst Grenzfälle der Oberfläche ab: eine fast volle Platte, eine
//! fehlgeschlagene Unit, lange Namen, Sicherheitsupdates, ein ausstehender Neustart,
//! abgewiesene Logins.

use std::net::IpAddr;

use chrono::{DateTime, Duration, Utc};
use opspulse_shared::model::caddy::{
    CaddyConfigFile, CaddyStatus, CaddyValidation, CertificateIssuerKind, ManagedCertificate,
};
use opspulse_shared::model::drift::{
    FileBody, FileContent, FileHashOutcome, FileHashResult, FileMetadata,
};
use opspulse_shared::model::host::{
    CpuMetrics, DiskUsage, DistroFamily, DistroInfo, HostCapabilities, HostInfo, HostMetrics,
    ListeningPort, LoadAverage, MemoryMetrics, NetworkInterfaceIo, ProcessRef, TransportProtocol,
};
use opspulse_shared::model::journal::{JournalEntry, JournalPage, JournalQuery, SyslogPriority};
use opspulse_shared::model::packages::{
    PackageManager, PendingUpdate, RebootReason, RebootStatus, UpdateReport,
};
use opspulse_shared::model::quadlet::{QuadletEntry, QuadletFile};
use opspulse_shared::model::security::{
    AuthLogSource, FailedLogin, FailedLoginKind, FirewallBackend, FirewallBackendStatus,
    FirewallDetail, FirewallReport, FirewalldZone, LoginSession, SelinuxMode, SelinuxStatus,
};
use opspulse_shared::model::systemd::{ActiveState, TimerInfo, UnitStatus, UnitSummary};
use opspulse_shared::names::{JournalCursor, QuadletFileName, Scope, Sha256Hex, UnitName};
use opspulse_shared::{AgentError, AgentErrorCode, AgentRequest, AgentResponse, PROTOCOL_VERSION};

pub const HOSTNAME: &str = "demo-01.example.internal";
const GIB: u64 = 1024 * 1024 * 1024;

fn now() -> DateTime<Utc> {
    Utc::now()
}

pub fn answer(req: &AgentRequest) -> Result<AgentResponse, AgentError> {
    if req.is_mutating() {
        return Err(AgentError::new(
            AgentErrorCode::Forbidden,
            "mutations are disabled (fake agent for UI tests)",
        ));
    }
    Ok(match req {
        AgentRequest::Ping => AgentResponse::Pong {
            agent_version: env!("CARGO_PKG_VERSION").into(),
            protocol_version: PROTOCOL_VERSION,
        },
        AgentRequest::HostInfo => AgentResponse::HostInfo(host_info()),
        AgentRequest::HostMetrics => AgentResponse::HostMetrics(host_metrics()),
        AgentRequest::ListeningPorts => AgentResponse::ListeningPorts(ports()),
        AgentRequest::ListUnits(p) => {
            let all = units(&p.scope);
            AgentResponse::Units(
                all.into_iter()
                    .filter(|u| p.names.is_empty() || p.names.iter().any(|n| n.as_str() == u.name))
                    .filter(|u| {
                        p.kinds.is_empty()
                            || UnitName::parse(u.name.clone())
                                .is_ok_and(|n| p.kinds.contains(&n.kind()))
                    })
                    .collect(),
            )
        }
        AgentRequest::UnitStatus { scope, unit } => {
            let summary = units(scope)
                .into_iter()
                .find(|u| u.name == unit.as_str())
                .ok_or_else(|| {
                    AgentError::new(AgentErrorCode::NotFound, format!("unit {unit} not found"))
                })?;
            AgentResponse::UnitStatus(unit_status(scope.clone(), summary))
        }
        AgentRequest::JournalQuery(q) => {
            let n = q.max_entries.min(200) as usize;
            let entries = journal_entries(q, n);
            AgentResponse::Journal(JournalPage {
                last_cursor: entries.last().map(|e| e.cursor.clone()),
                truncated: false,
                entries,
            })
        }
        AgentRequest::CaddyStatus => AgentResponse::CaddyStatus(CaddyStatus {
            installed: true,
            version: Some("v2.9.1".into()),
            service_state: Some(ActiveState::Active),
            admin_api_reachable: true,
            caddyfile_path: "/etc/caddy/Caddyfile".into(),
        }),
        AgentRequest::CaddyReadConfig => AgentResponse::CaddyConfig(CaddyConfigFile {
            path: "/etc/caddy/Caddyfile".into(),
            content: CADDYFILE.into(),
            sha256: Sha256Hex::digest(CADDYFILE),
            modified_at: Some(now() - Duration::days(3)),
        }),
        AgentRequest::CaddyValidate { caddyfile } => {
            AgentResponse::CaddyValidation(CaddyValidation {
                valid: !caddyfile.contains("{{"),
                output: "Valid configuration".into(),
                warnings: vec![],
            })
        }
        AgentRequest::CaddyCertificates => AgentResponse::CaddyCertificates(certificates()),
        AgentRequest::UpdateCheck { refresh_metadata } => {
            AgentResponse::Updates(updates(*refresh_metadata))
        }
        AgentRequest::RebootStatus => AgentResponse::Reboot(reboot()),
        AgentRequest::FirewallStatus => AgentResponse::Firewall(firewall()),
        AgentRequest::SelinuxStatus => AgentResponse::Selinux(SelinuxStatus {
            supported: true,
            current_mode: SelinuxMode::Enforcing,
            config_mode: Some(SelinuxMode::Enforcing),
            policy: Some("targeted".into()),
            container_selinux: Some(true),
            recent_denials: Some(2),
        }),
        AgentRequest::ActiveSessions => AgentResponse::Sessions(sessions()),
        AgentRequest::FailedLogins { limit, .. } => {
            AgentResponse::FailedLogins(failed_logins().into_iter().take(*limit as usize).collect())
        }
        AgentRequest::ListQuadlets { scope } => {
            AgentResponse::Quadlets(quadlets(scope).into_iter().map(|(e, _)| e).collect())
        }
        AgentRequest::ReadQuadlet { scope, name } => {
            let (entry, content) = quadlets(scope)
                .into_iter()
                .find(|(e, _)| e.name == *name)
                .ok_or_else(|| {
                    AgentError::new(AgentErrorCode::NotFound, format!("{name} not found"))
                })?;
            AgentResponse::Quadlet(QuadletFile {
                entry,
                content: content.into(),
            })
        }
        AgentRequest::HashFiles { paths } => AgentResponse::FileHashes(
            paths
                .iter()
                .map(|p| FileHashResult {
                    path: p.clone(),
                    outcome: match file_text(p.as_str()) {
                        Some(text) => FileHashOutcome::Present {
                            sha256: Sha256Hex::digest(text),
                            metadata: file_meta(text),
                        },
                        None => FileHashOutcome::Missing,
                    },
                })
                .collect(),
        ),
        AgentRequest::ReadFile { path, .. } => {
            let text = file_text(path.as_str()).ok_or_else(|| {
                AgentError::new(AgentErrorCode::NotFound, format!("{path} not found"))
            })?;
            AgentResponse::FileContent(FileContent {
                path: path.clone(),
                sha256: Sha256Hex::digest(text),
                metadata: file_meta(text),
                body: FileBody::Text(text.into()),
            })
        }
        // Verändernde Anfragen sind oben abgefangen, Streams behandelt main.rs.
        AgentRequest::UnitAction { .. }
        | AgentRequest::DaemonReload { .. }
        | AgentRequest::CaddyApply { .. }
        | AgentRequest::WriteQuadlet { .. }
        | AgentRequest::DeleteQuadlet { .. }
        | AgentRequest::JournalFollow(_) => {
            return Err(AgentError::new(
                AgentErrorCode::InvalidRequest,
                "not supported by the fake agent",
            ));
        }
    })
}

fn host_info() -> HostInfo {
    let uptime = 41 * 86_400 + 5 * 3600;
    HostInfo {
        hostname: HOSTNAME.into(),
        distro: DistroInfo {
            id: "rocky".into(),
            id_like: vec!["rhel".into(), "centos".into(), "fedora".into()],
            name: "Rocky Linux".into(),
            pretty_name: "Rocky Linux 9.5 (Blue Onyx)".into(),
            version_id: Some("9.5".into()),
            family: DistroFamily::RedHat,
            kernel_release: "5.14.0-503.14.1.el9_5.x86_64".into(),
            architecture: "x86_64".into(),
        },
        agent_version: env!("CARGO_PKG_VERSION").into(),
        protocol_version: PROTOCOL_VERSION,
        boot_time: now() - Duration::seconds(uptime),
        uptime_secs: uptime as u64,
        capabilities: HostCapabilities {
            systemd: true,
            podman: true,
            caddy: true,
            firewalld: true,
            ufw: false,
            nftables: true,
            selinux: true,
            dnf: true,
            apt: false,
        },
        mutations_allowed: false,
        unit_allowlist: vec![
            "caddy.service".into(),
            "backup.timer".into(),
            "nightly-report.service".into(),
        ],
        quadlet_users: vec!["ops".into()],
    }
}

/// Werte schwanken langsam mit der Zeit, damit die Diagramme Kurven zeigen.
fn host_metrics() -> HostMetrics {
    let t = now().timestamp() as f64;
    let wave = |period: f64, phase: f64| ((t / period + phase).sin() + 1.0) / 2.0;
    let cpu = 18.0 + 46.0 * wave(900.0, 0.0) as f32;
    let used = (9.5 + 3.0 * wave(1800.0, 1.0)) * GIB as f64;
    HostMetrics {
        collected_at: now(),
        cpu: CpuMetrics {
            logical_cores: 8,
            usage_percent: cpu,
            per_core_percent: (0..8)
                .map(|i| (cpu + (i as f32 * 7.0) % 30.0 - 10.0).clamp(0.0, 100.0))
                .collect(),
            load_average: LoadAverage {
                one: 1.8 + 3.0 * wave(600.0, 0.5),
                five: 2.1,
                fifteen: 1.9,
            },
        },
        memory: MemoryMetrics {
            total_bytes: 16 * GIB,
            used_bytes: used as u64,
            available_bytes: 16 * GIB - used as u64,
            swap_total_bytes: 4 * GIB,
            swap_used_bytes: GIB / 3,
        },
        disks: vec![
            disk("/", "/dev/mapper/rl-root", "xfs", 70, 0.52),
            disk(
                "/var/lib/containers",
                "/dev/mapper/rl-containers",
                "xfs",
                200,
                0.915,
            ),
            disk("/home", "/dev/mapper/rl-home", "xfs", 120, 0.31),
            disk("/boot", "/dev/vda1", "xfs", 1, 0.38),
        ],
        network: vec![
            NetworkInterfaceIo {
                interface: "eth0".into(),
                rx_bytes_total: 812 * GIB + (t as u64 % 100_000) * 4096,
                tx_bytes_total: 233 * GIB + (t as u64 % 100_000) * 1024,
            },
            NetworkInterfaceIo {
                interface: "tailscale0".into(),
                rx_bytes_total: 14 * GIB,
                tx_bytes_total: 9 * GIB,
            },
        ],
    }
}

fn disk(mount: &str, device: &str, fs: &str, size_gib: u64, used: f64) -> DiskUsage {
    let total = size_gib * GIB;
    DiskUsage {
        mount_point: mount.into(),
        device: device.into(),
        fs_type: fs.into(),
        total_bytes: total,
        available_bytes: (total as f64 * (1.0 - used)) as u64,
        read_only: false,
    }
}

fn ports() -> Vec<ListeningPort> {
    let p =
        |proto, addr: &str, port, pid, name: &str, user: &str, unit: Option<&str>| ListeningPort {
            protocol: proto,
            address: addr.parse::<IpAddr>().unwrap(),
            port,
            process: Some(ProcessRef {
                pid,
                name: name.into(),
                user: Some(user.into()),
                unit: unit.map(Into::into),
            }),
        };
    vec![
        p(
            TransportProtocol::Tcp,
            "0.0.0.0",
            22,
            1012,
            "sshd",
            "root",
            Some("sshd.service"),
        ),
        p(
            TransportProtocol::Tcp,
            "0.0.0.0",
            80,
            2231,
            "caddy",
            "caddy",
            Some("caddy.service"),
        ),
        p(
            TransportProtocol::Tcp,
            "0.0.0.0",
            443,
            2231,
            "caddy",
            "caddy",
            Some("caddy.service"),
        ),
        p(
            TransportProtocol::Udp,
            "0.0.0.0",
            443,
            2231,
            "caddy",
            "caddy",
            Some("caddy.service"),
        ),
        p(
            TransportProtocol::Tcp,
            "127.0.0.1",
            5432,
            3310,
            "postgres",
            "postgres",
            Some("postgres.service"),
        ),
        p(
            TransportProtocol::Tcp,
            "100.64.0.7",
            7480,
            4120,
            "opspulse-server",
            "opspulse",
            Some("opspulse.service"),
        ),
        p(
            TransportProtocol::Tcp,
            "::",
            9100,
            1550,
            "node_exporter",
            "nobody",
            Some("node-exporter.service"),
        ),
        p(
            TransportProtocol::Udp,
            "127.0.0.53",
            53,
            801,
            "systemd-resolve",
            "systemd-resolve",
            Some("systemd-resolved.service"),
        ),
        ListeningPort {
            protocol: TransportProtocol::Tcp,
            address: "0.0.0.0".parse().unwrap(),
            port: 8443,
            process: None,
        },
    ]
}

fn unit(name: &str, desc: &str, state: ActiveState, sub: &str, file: &str) -> UnitSummary {
    UnitSummary {
        name: name.into(),
        description: desc.into(),
        load_state: "loaded".into(),
        active_state: state,
        sub_state: sub.into(),
        unit_file_state: Some(file.into()),
    }
}

fn units(scope: &Scope) -> Vec<UnitSummary> {
    use ActiveState::*;
    match scope {
        Scope::System => vec![
            unit(
                "caddy.service",
                "Caddy web server",
                Active,
                "running",
                "enabled",
            ),
            unit(
                "sshd.service",
                "OpenSSH server daemon",
                Active,
                "running",
                "enabled",
            ),
            unit(
                "postgres.service",
                "PostgreSQL database server",
                Active,
                "running",
                "enabled",
            ),
            unit(
                "backup.service",
                "Nightly restic backup to offsite storage",
                Inactive,
                "dead",
                "static",
            ),
            unit(
                "backup.timer",
                "Run the nightly backup",
                Active,
                "waiting",
                "enabled",
            ),
            unit(
                "nightly-report.service",
                "Send the nightly report with a deliberately long description to test wrapping",
                Failed,
                "failed",
                "enabled",
            ),
            unit(
                "node-exporter.service",
                "Prometheus node exporter",
                Active,
                "running",
                "enabled",
            ),
            unit(
                "firewalld.service",
                "firewalld - dynamic firewall daemon",
                Active,
                "running",
                "enabled",
            ),
            unit(
                "podman.socket",
                "Podman API Socket",
                Active,
                "listening",
                "enabled",
            ),
            unit(
                "dnf-makecache.timer",
                "dnf makecache --timer",
                Active,
                "waiting",
                "enabled",
            ),
            unit(
                "systemd-resolved.service",
                "Network Name Resolution",
                Active,
                "running",
                "enabled",
            ),
            unit(
                "mnt-backup.mount",
                "Backup volume",
                Activating,
                "mounting",
                "generated",
            ),
        ],
        Scope::User { .. } => vec![
            unit(
                "web.service",
                "Web frontend (Quadlet)",
                Active,
                "running",
                "generated",
            ),
            unit(
                "worker.service",
                "Queue worker (Quadlet)",
                Active,
                "running",
                "generated",
            ),
            unit(
                "app-net-network.service",
                "App network (Quadlet)",
                Active,
                "exited",
                "generated",
            ),
        ],
    }
}

fn unit_status(scope: Scope, summary: UnitSummary) -> UnitStatus {
    let running = summary.active_state == ActiveState::Active && summary.sub_state == "running";
    let failed = summary.active_state == ActiveState::Failed;
    let timer = summary.name.ends_with(".timer").then(|| TimerInfo {
        next_elapse: Some(now() + Duration::hours(9)),
        last_trigger: Some(now() - Duration::hours(15)),
        triggers_unit: Some(summary.name.replace(".timer", ".service")),
        persistent: true,
    });
    UnitStatus {
        scope,
        main_pid: running.then_some(2231),
        active_enter_timestamp: Some(now() - Duration::hours(if failed { 7 } else { 26 })),
        memory_current_bytes: running.then_some(148 * 1024 * 1024),
        cpu_usage_nsec: running.then_some(4_321_000_000_000),
        tasks_current: running.then_some(14),
        restart_count: Some(if failed { 3 } else { 0 }),
        result: Some(if failed {
            "exit-code".into()
        } else {
            "success".into()
        }),
        fragment_path: Some(format!("/etc/systemd/system/{}", summary.name)),
        source_path: None,
        timer,
        summary,
    }
}

const MESSAGES: [(&str, SyslogPriority, &str); 10] = [
    (
        "caddy.service",
        SyslogPriority::Info,
        "{\"level\":\"info\",\"msg\":\"handled request\",\"status\":200,\"uri\":\"/api/health\",\"duration\":0.0012}",
    ),
    (
        "sshd.service",
        SyslogPriority::Info,
        "Accepted publickey for ops from 100.64.0.12 port 52144 ssh2: ED25519 SHA256:k3b9F2",
    ),
    (
        "postgres.service",
        SyslogPriority::Notice,
        "checkpoint complete: wrote 412 buffers (2.5%); 0 WAL file(s) added, 0 removed, 1 recycled",
    ),
    (
        "backup.service",
        SyslogPriority::Info,
        "restic: processed 18432 files, 42.118 GiB in 6:42",
    ),
    (
        "nightly-report.service",
        SyslogPriority::Err,
        "smtp: connection refused by mail.example.internal:587 (dial tcp 10.0.0.5:587: connect: connection refused)",
    ),
    (
        "caddy.service",
        SyslogPriority::Warning,
        "{\"level\":\"warn\",\"msg\":\"certificate expires soon\",\"identifiers\":[\"legacy.example.org\"],\"remaining\":\"9 days\"}",
    ),
    (
        "podman.socket",
        SyslogPriority::Info,
        "Started podman API service for user ops",
    ),
    (
        "firewalld.service",
        SyslogPriority::Warning,
        "WARNING: AllowZoneDrifting is enabled. This is considered an insecure configuration option.",
    ),
    (
        "systemd-resolved.service",
        SyslogPriority::Debug,
        "Using degraded feature set UDP instead of UDP+EDNS0 for DNS server 10.0.0.1.",
    ),
    (
        "nightly-report.service",
        SyslogPriority::Crit,
        "fatal: giving up after 3 attempts; report for 2026-11-28 was not sent",
    ),
];

pub fn journal_entries(q: &JournalQuery, n: usize) -> Vec<JournalEntry> {
    let base = now();
    let mut out: Vec<JournalEntry> = (0..n * 3)
        .rev()
        .map(|i| {
            let (unit, prio, msg) = MESSAGES[i % MESSAGES.len()];
            entry(
                base - Duration::seconds(37 * i as i64 + 5),
                unit,
                prio,
                msg,
                i as u64,
            )
        })
        .filter(|e| matches_query(q, e))
        .collect();
    let skip = out.len().saturating_sub(n);
    out.drain(..skip);
    out
}

pub fn live_entry(q: &JournalQuery, n: u64) -> JournalEntry {
    let unit = q
        .units
        .first()
        .map(|u| u.as_str().to_string())
        .unwrap_or_else(|| "caddy.service".into());
    let mut e = entry(
        now(),
        "caddy.service",
        SyslogPriority::Info,
        MESSAGES[0].2,
        100_000 + n,
    );
    e.unit = Some(unit.clone());
    e.identifier = Some(unit.trim_end_matches(".service").into());
    e
}

fn entry(ts: DateTime<Utc>, unit: &str, prio: SyslogPriority, msg: &str, seq: u64) -> JournalEntry {
    JournalEntry {
        cursor: JournalCursor::parse(format!("s=fake;i={seq:x}")).unwrap(),
        timestamp: ts,
        priority: Some(prio),
        unit: Some(unit.into()),
        identifier: Some(unit.split('.').next().unwrap_or(unit).into()),
        pid: Some(1000 + (seq % 900) as u32),
        message: msg.into(),
    }
}

fn matches_query(q: &JournalQuery, e: &JournalEntry) -> bool {
    let unit_ok = q.units.is_empty()
        || q.units
            .iter()
            .any(|u| Some(u.as_str()) == e.unit.as_deref());
    let prio_ok = q
        .max_priority
        .is_none_or(|max| e.priority.is_none_or(|p| p <= max));
    let text_ok = q
        .contains
        .as_deref()
        .is_none_or(|c| e.message.to_lowercase().contains(&c.to_lowercase()));
    let since_ok = q.since.is_none_or(|s| e.timestamp >= s);
    let until_ok = q.until.is_none_or(|u| e.timestamp <= u);
    unit_ok && prio_ok && text_ok && since_ok && until_ok
}

const CADDYFILE: &str = r#"{
	email ops@example.internal
}

app.example.org {
	encode zstd gzip
	reverse_proxy 127.0.0.1:8080
}

grafana.example.org {
	reverse_proxy 127.0.0.1:3000
}

legacy.example.org {
	tls internal
	reverse_proxy 127.0.0.1:8081 {
		header_up X-Forwarded-Proto {scheme}
	}
}
"#;

fn certificates() -> Vec<ManagedCertificate> {
    let cert =
        |subjects: &[&str], kind, issuer: &str, days_left: i64, serial: &str| ManagedCertificate {
            subjects: subjects.iter().map(|s| s.to_string()).collect(),
            issuer: issuer.into(),
            issuer_kind: kind,
            not_before: now() - Duration::days(90 - days_left),
            not_after: now() + Duration::days(days_left),
            serial_hex: serial.into(),
            storage_path: format!(
                "/var/lib/caddy/.local/share/caddy/certificates/{}",
                subjects[0]
            ),
        };
    vec![
        cert(
            &["app.example.org"],
            CertificateIssuerKind::Acme,
            "Let's Encrypt R11",
            61,
            "04a1b2c3d4e5f60718293a4b5c6d7e8f",
        ),
        cert(
            &["grafana.example.org"],
            CertificateIssuerKind::Acme,
            "Let's Encrypt R10",
            23,
            "03ffeeddccbbaa99887766554433221",
        ),
        cert(
            &["legacy.example.org"],
            CertificateIssuerKind::Internal,
            "Caddy Local Authority - ECC Intermediate",
            9,
            "7c1d2e3f40516273",
        ),
    ]
}

fn updates(refreshed: bool) -> UpdateReport {
    let u =
        |name: &str, from: &str, to: &str, repo: &str, sec: Option<(&str, &str)>| PendingUpdate {
            name: name.into(),
            arch: Some("x86_64".into()),
            installed_version: Some(from.into()),
            available_version: to.into(),
            repository: Some(repo.into()),
            security: sec.is_some(),
            advisory: sec.map(|(a, _)| a.into()),
            severity: sec.map(|(_, s)| s.into()),
        };
    let updates = vec![
        u(
            "kernel",
            "5.14.0-503.14.1.el9_5",
            "5.14.0-503.21.1.el9_5",
            "baseos",
            Some(("RLSA-2026:1182", "Important")),
        ),
        u(
            "openssl-libs",
            "1:3.2.2-6.el9_5",
            "1:3.2.2-6.el9_5.1",
            "baseos",
            Some(("RLSA-2026:1204", "Moderate")),
        ),
        u(
            "podman",
            "5:5.2.2-11.el9_5",
            "5:5.2.2-13.el9_5",
            "appstream",
            None,
        ),
        u(
            "caddy",
            "2.9.1-1.el9",
            "2.10.0-1.el9",
            "copr:copr.fedorainfracloud.org:group_caddy:caddy",
            None,
        ),
        u(
            "python3-libs-with-a-rather-long-package-name-for-wrapping",
            "3.9.19-8.el9_5.1",
            "3.9.21-1.el9_5",
            "baseos",
            None,
        ),
    ];
    UpdateReport {
        manager: PackageManager::Dnf,
        checked_at: if refreshed {
            now()
        } else {
            now() - Duration::hours(2)
        },
        metadata_refreshed: refreshed,
        security_count: updates.iter().filter(|x| x.security).count() as u32,
        updates,
        reboot: reboot(),
    }
}

fn reboot() -> RebootStatus {
    RebootStatus {
        required: true,
        reasons: vec![RebootReason::NewerKernel {
            running: "5.14.0-503.14.1.el9_5.x86_64".into(),
            installed: "5.14.0-503.21.1.el9_5.x86_64".into(),
        }],
        running_kernel: "5.14.0-503.14.1.el9_5.x86_64".into(),
        triggering_packages: vec!["kernel-core".into()],
        checked_at: now() - Duration::minutes(12),
    }
}

fn firewall() -> FirewallReport {
    let zone =
        |name: &str, active, ifaces: &[&str], services: &[&str], ports: &[&str]| FirewalldZone {
            name: name.into(),
            active,
            target: "default".into(),
            interfaces: ifaces.iter().map(|s| s.to_string()).collect(),
            sources: vec![],
            services: services.iter().map(|s| s.to_string()).collect(),
            ports: ports.iter().map(|s| s.to_string()).collect(),
            forward_ports: vec![],
            rich_rules: if name == "public" {
                vec!["rule family=\"ipv4\" source address=\"203.0.113.0/24\" drop".into()]
            } else {
                vec![]
            },
            masquerade: false,
        };
    FirewallReport {
        primary: Some(FirewallBackend::Firewalld),
        backends: vec![
            FirewallBackendStatus {
                backend: FirewallBackend::Firewalld,
                installed: true,
                active: true,
                detail: Some(FirewallDetail::Firewalld {
                    default_zone: "public".into(),
                    zones: vec![
                        zone(
                            "public",
                            true,
                            &["eth0"],
                            &["ssh", "http", "https", "cockpit"],
                            &["443/udp"],
                        ),
                        zone(
                            "trusted",
                            true,
                            &["tailscale0"],
                            &[],
                            &["7480/tcp", "9100/tcp"],
                        ),
                        zone("drop", false, &[], &[], &[]),
                    ],
                }),
                error: None,
            },
            FirewallBackendStatus {
                backend: FirewallBackend::Nftables,
                installed: true,
                active: true,
                detail: None,
                error: None,
            },
            FirewallBackendStatus {
                backend: FirewallBackend::Ufw,
                installed: false,
                active: false,
                detail: None,
                error: None,
            },
        ],
    }
}

fn sessions() -> Vec<LoginSession> {
    vec![
        LoginSession {
            id: "14".into(),
            user: "ops".into(),
            uid: 1000,
            tty: Some("pts/0".into()),
            remote_host: Some("100.64.0.12".into()),
            service: "sshd".into(),
            class: "user".into(),
            state: "active".into(),
            started_at: Some(now() - Duration::minutes(42)),
        },
        LoginSession {
            id: "9".into(),
            user: "root".into(),
            uid: 0,
            tty: Some("tty1".into()),
            remote_host: None,
            service: "login".into(),
            class: "user".into(),
            state: "online".into(),
            started_at: Some(now() - Duration::days(6)),
        },
        LoginSession {
            id: "c3".into(),
            user: "ops".into(),
            uid: 1000,
            tty: None,
            remote_host: None,
            service: "systemd-user".into(),
            class: "manager".into(),
            state: "active".into(),
            started_at: Some(now() - Duration::days(41)),
        },
    ]
}

fn failed_logins() -> Vec<FailedLogin> {
    let f = |mins: i64, kind, user: Option<&str>, ip: &str, port, raw: &str| FailedLogin {
        timestamp: now() - Duration::minutes(mins),
        kind,
        user: user.map(Into::into),
        source_ip: Some(ip.parse().unwrap()),
        source_port: Some(port),
        service: "sshd".into(),
        source: AuthLogSource::Journal,
        raw: raw.into(),
    };
    vec![
        f(
            3,
            FailedLoginKind::InvalidUser,
            Some("admin"),
            "203.0.113.45",
            40112,
            "Invalid user admin from 203.0.113.45 port 40112",
        ),
        f(
            4,
            FailedLoginKind::InvalidUser,
            Some("oracle"),
            "203.0.113.45",
            40188,
            "Invalid user oracle from 203.0.113.45 port 40188",
        ),
        f(
            19,
            FailedLoginKind::PreauthDisconnect,
            None,
            "198.51.100.7",
            55021,
            "Connection closed by authenticating user root 198.51.100.7 port 55021 [preauth]",
        ),
        f(
            61,
            FailedLoginKind::WrongPassword,
            Some("ops"),
            "2001:db8::42",
            61022,
            "Failed password for ops from 2001:db8::42 port 61022 ssh2",
        ),
        f(
            180,
            FailedLoginKind::PublicKeyRejected,
            Some("deploy"),
            "192.0.2.10",
            33201,
            "Connection closed by invalid user deploy 192.0.2.10 port 33201 [preauth]",
        ),
    ]
}

const WEB_CONTAINER: &str = "[Unit]\nDescription=Web frontend\n\n[Container]\nImage=ghcr.io/example/web:1.8.2\nContainerName=web\nNetwork=app.network\nPublishPort=127.0.0.1:8080:8080\nEnvironment=TZ=Europe/Berlin\nHealthCmd=wget -qO- http://127.0.0.1:8080/health\nAutoUpdate=registry\n\n[Service]\nRestart=always\n\n[Install]\nWantedBy=default.target\n";
const WORKER_CONTAINER: &str = "[Unit]\nDescription=Queue worker\nAfter=web.service\n\n[Container]\nImage=ghcr.io/example/worker:1.8.2\nContainerName=worker\nNetwork=app.network\nVolume=worker-data.volume:/data:Z\n\n[Service]\nRestart=on-failure\n";
const APP_NETWORK: &str = "[Network]\nSubnet=10.89.1.0/24\nLabel=app=example\n";
const DATA_VOLUME: &str = "[Volume]\nLabel=app=example\n";

fn quadlets(scope: &Scope) -> Vec<(QuadletEntry, &'static str)> {
    let dir = match scope {
        Scope::System => "/etc/containers/systemd".to_string(),
        Scope::User { user } => format!("/home/{user}/.config/containers/systemd"),
    };
    let files: &[(&str, &str, Option<ActiveState>)] = match scope {
        Scope::System => &[(
            "monitoring.container",
            "[Container]\nImage=docker.io/prom/node-exporter:v1.8.2\nNetwork=host\n",
            Some(ActiveState::Active),
        )],
        Scope::User { .. } => &[
            ("web.container", WEB_CONTAINER, Some(ActiveState::Active)),
            (
                "worker.container",
                WORKER_CONTAINER,
                Some(ActiveState::Active),
            ),
            ("app.network", APP_NETWORK, Some(ActiveState::Active)),
            ("worker-data.volume", DATA_VOLUME, None),
        ],
    };
    files
        .iter()
        .map(|(name, content, state)| {
            let n = QuadletFileName::parse(*name).unwrap();
            let stem = name.rsplit_once('.').map(|(s, _)| s).unwrap_or(name);
            let service = match n.kind() {
                opspulse_shared::names::QuadletKind::Container => format!("{stem}.service"),
                k => format!("{stem}-{}.service", k.extension()),
            };
            (
                QuadletEntry {
                    scope: scope.clone(),
                    kind: n.kind(),
                    path: format!("{dir}/{name}"),
                    size_bytes: content.len() as u64,
                    sha256: Sha256Hex::digest(content),
                    modified_at: Some(now() - Duration::days(5)),
                    service_name: service,
                    service_state: *state,
                    name: n,
                },
                *content,
            )
        })
        .collect()
}

fn file_text(path: &str) -> Option<&'static str> {
    Some(match path {
        "/etc/hosts" => {
            "127.0.0.1   localhost localhost.localdomain\n::1         localhost localhost.localdomain\n100.64.0.7  demo-01.example.internal demo-01\n"
        }
        "/etc/fstab" => {
            "/dev/mapper/rl-root  /                    xfs  defaults  0 0\nUUID=4f1c-77a2       /boot                xfs  defaults  0 0\n/dev/mapper/rl-home  /home                xfs  defaults  0 0\n"
        }
        "/etc/ssh/sshd_config" => {
            "Include /etc/ssh/sshd_config.d/*.conf\nPermitRootLogin no\nPasswordAuthentication no\nAllowUsers ops deploy\n"
        }
        "/etc/caddy/Caddyfile" => CADDYFILE,
        _ => return None,
    })
}

fn file_meta(text: &str) -> FileMetadata {
    FileMetadata {
        size_bytes: text.len() as u64,
        modified_at: Some(now() - Duration::days(12)),
        mode: 0o644,
        uid: 0,
        gid: 0,
        selinux_context: Some("system_u:object_r:etc_t:s0".into()),
    }
}
