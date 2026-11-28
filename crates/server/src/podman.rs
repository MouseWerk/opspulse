//! Podman über die Docker-kompatible API (bollard).
//!
//! Die Containerliste mit Ressourcenwerten ist teuer (eine Stats-Abfrage je
//! Container). Ein Hintergrund-Worker aktualisiert deshalb alle 15 Sekunden
//! einen Schnappschuss; die API liefert diesen aus.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use bollard::Docker;
use bollard::container::LogOutput;
use bollard::models::{ContainerInspectResponse, ContainerStatsResponse, ContainerSummary};
use bollard::query_parameters::{
    InspectContainerOptions, ListContainersOptions, LogsOptions, RestartContainerOptions,
    StartContainerOptions, StatsOptions, StopContainerOptions,
};
use futures::{Stream, StreamExt};
use serde::Serialize;
use tokio::sync::RwLock;

#[derive(Debug, Clone, Serialize)]
pub struct PortMapping {
    pub host_ip: Option<String>,
    pub host_port: Option<u16>,
    pub container_port: u16,
    pub protocol: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ZombieReason {
    /// Healthcheck meldet `unhealthy`.
    Unhealthy { failing_streak: i64 },
    /// Mehrere Neustarts in kurzer Zeit.
    RestartLoop { restarts: i64, window_minutes: i64 },
    /// Container hängt im Zustand `restarting`.
    Restarting,
}

#[derive(Debug, Clone, Serialize)]
pub struct ContainerInfo {
    pub id: String,
    pub short_id: String,
    pub name: String,
    pub image: String,
    pub image_id: String,
    /// `running`, `exited`, `paused`, `restarting`, `created`, `dead`.
    pub state: String,
    pub status_text: String,
    pub created_at: Option<String>,
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
    pub exit_code: Option<i64>,
    pub oom_killed: bool,
    pub uptime_secs: Option<i64>,
    pub ports: Vec<PortMapping>,
    /// `healthy`, `unhealthy`, `starting` oder `None` ohne Healthcheck.
    pub health: Option<String>,
    pub health_failing_streak: Option<i64>,
    pub restart_count: i64,
    pub cpu_percent: Option<f64>,
    pub memory_bytes: Option<u64>,
    pub memory_limit_bytes: Option<u64>,
    /// Systemd-Unit, falls der Container aus einem Quadlet stammt.
    pub systemd_unit: Option<String>,
    pub pod: Option<String>,
    pub labels: HashMap<String, String>,
    pub zombie: Option<ZombieReason>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Snapshot {
    pub refreshed_at: Option<String>,
    pub reachable: bool,
    pub error: Option<String>,
    pub engine: Option<String>,
    pub version: Option<String>,
    pub containers: Vec<ContainerInfo>,
}

#[derive(Debug, Clone, Serialize)]
pub struct LogLine {
    pub timestamp: Option<String>,
    pub stream: &'static str,
    pub line: String,
}

#[derive(Clone)]
pub struct Podman {
    docker: Docker,
    snapshot: Arc<RwLock<Snapshot>>,
}

pub fn short(id: &str) -> String {
    id.chars().take(12).collect()
}

impl Podman {
    /// `socket` ist ein Unix-Socket-Pfad (`/run/podman/podman.sock`, `unix://...`)
    /// oder eine HTTP-Adresse (`tcp://proxy:2375`, `http://...`), etwa ein
    /// Socket-Proxy, der nur lesende Aufrufe durchlässt.
    pub fn connect(socket: &str) -> anyhow::Result<Self> {
        let docker = if let Some(addr) = socket.strip_prefix("tcp://") {
            Docker::connect_with_http(&format!("http://{addr}"), 30, bollard::API_DEFAULT_VERSION)?
        } else if socket.starts_with("http://") {
            Docker::connect_with_http(socket, 30, bollard::API_DEFAULT_VERSION)?
        } else {
            let path = socket.strip_prefix("unix://").unwrap_or(socket);
            Docker::connect_with_unix(path, 30, bollard::API_DEFAULT_VERSION)?
        };
        Ok(Self {
            docker,
            snapshot: Arc::new(RwLock::new(Snapshot::default())),
        })
    }

    pub async fn snapshot(&self) -> Snapshot {
        self.snapshot.read().await.clone()
    }

    /// Sucht im Schnappschuss und fragt sonst direkt nach (neue Container
    /// erscheinen erst mit der nächsten Auffrischung im Schnappschuss).
    pub async fn find(&self, id_or_name: &str) -> Option<ContainerInfo> {
        let cached = self
            .snapshot
            .read()
            .await
            .containers
            .iter()
            .find(|c| c.id == id_or_name || c.short_id == id_or_name || c.name == id_or_name)
            .cloned();
        match cached {
            Some(c) => Some(c),
            None => self.lookup(id_or_name).await,
        }
    }

    async fn lookup(&self, id_or_name: &str) -> Option<ContainerInfo> {
        if id_or_name.is_empty()
            || id_or_name.len() > 128
            || !id_or_name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
        {
            return None;
        }
        let inspect = self
            .docker
            .inspect_container(id_or_name, None::<InspectContainerOptions>)
            .await
            .ok()?;
        let id = inspect.id.clone()?;
        let mut filters = HashMap::new();
        filters.insert("id".to_string(), vec![id.clone()]);
        let summary = self
            .docker
            .list_containers(Some(ListContainersOptions {
                all: true,
                filters: Some(filters),
                ..Default::default()
            }))
            .await
            .ok()?
            .into_iter()
            .next()?;
        Some(build_info(summary, Some(inspect), None))
    }

    /// Fragt Liste, Details und Ressourcen neu ab und ersetzt den Schnappschuss.
    /// `restart_history` liefert je Container-Name die Neustarts im Fenster.
    pub async fn refresh(&self, restart_history: &HashMap<String, i64>) -> Snapshot {
        // Zwei Schritte: erst Liste und Zustände (schnell, auch direkt nach dem
        // Start), dann die Ressourcenwerte. Eine Stats-Abfrage dauert je Container
        // bis zu zwei Sekunden; bis sie da sind, gelten die Werte der letzten Runde.
        let previous: HashMap<String, (Option<f64>, Option<u64>, Option<u64>)> = self
            .snapshot
            .read()
            .await
            .containers
            .iter()
            .map(|c| {
                (
                    c.id.clone(),
                    (c.cpu_percent, c.memory_bytes, c.memory_limit_bytes),
                )
            })
            .collect();
        let result = self.collect(restart_history, &previous).await;
        {
            let mut snap = self.snapshot.write().await;
            match result {
                Ok((containers, engine, version)) => {
                    *snap = Snapshot {
                        refreshed_at: Some(crate::db::now()),
                        reachable: true,
                        error: None,
                        engine,
                        version,
                        containers,
                    };
                }
                Err(e) => {
                    snap.reachable = false;
                    snap.error = Some(e.to_string());
                    snap.refreshed_at = Some(crate::db::now());
                    return snap.clone();
                }
            }
        }
        self.refresh_stats().await;
        self.snapshot.read().await.clone()
    }

    /// Holt CPU- und Speicherwerte aller laufenden Container und trägt sie ein.
    async fn refresh_stats(&self) {
        let running: Vec<String> = self
            .snapshot
            .read()
            .await
            .containers
            .iter()
            .filter(|c| c.state == "running")
            .map(|c| c.id.clone())
            .collect();
        let results: Vec<(String, (Option<f64>, Option<u64>, Option<u64>))> =
            futures::stream::iter(running)
                .map(|id| async move {
                    let stats = tokio::time::timeout(Duration::from_secs(5), async {
                        self.docker
                            .stats(
                                &id,
                                Some(StatsOptions {
                                    stream: false,
                                    one_shot: false,
                                }),
                            )
                            .next()
                            .await
                            .and_then(Result::ok)
                    })
                    .await
                    .ok()
                    .flatten();
                    (id, stats.map(resource_usage).unwrap_or_default())
                })
                .buffer_unordered(16)
                .collect()
                .await;
        let mut snap = self.snapshot.write().await;
        for (id, (cpu, mem, limit)) in results {
            if let Some(c) = snap.containers.iter_mut().find(|c| c.id == id) {
                if cpu.is_some() || mem.is_some() {
                    c.cpu_percent = cpu;
                    c.memory_bytes = mem;
                    c.memory_limit_bytes = limit;
                }
            }
        }
    }

    async fn collect(
        &self,
        restart_history: &HashMap<String, i64>,
        previous: &HashMap<String, (Option<f64>, Option<u64>, Option<u64>)>,
    ) -> Result<(Vec<ContainerInfo>, Option<String>, Option<String>), bollard::errors::Error> {
        let version = self.docker.version().await?;
        let engine = version
            .components
            .as_ref()
            .and_then(|c| c.first())
            .map(|c| c.name.clone())
            .or_else(|| version.platform.as_ref().map(|p| p.name.clone()));
        let list = self
            .docker
            .list_containers(Some(ListContainersOptions {
                all: true,
                ..Default::default()
            }))
            .await?;

        let futures = list.into_iter().map(|summary| async move {
            let id = summary.id.clone().unwrap_or_default();
            let inspect = self
                .docker
                .inspect_container(&id, None::<InspectContainerOptions>)
                .await
                .ok();
            let mut info = build_info(summary, inspect, None);
            if let Some((cpu, mem, limit)) = previous.get(&info.id) {
                if info.state == "running" {
                    info.cpu_percent = *cpu;
                    info.memory_bytes = *mem;
                    info.memory_limit_bytes = *limit;
                }
            }
            info
        });
        let mut containers: Vec<ContainerInfo> = futures::stream::iter(futures)
            .buffer_unordered(8)
            .collect()
            .await;
        for c in &mut containers {
            c.zombie = detect_zombie(c, restart_history.get(&c.name).copied().unwrap_or(0));
        }
        containers.sort_by(|a, b| a.name.cmp(&b.name));
        Ok((
            containers,
            engine,
            Some(version.version.unwrap_or_default()),
        ))
    }

    pub async fn start(&self, id: &str) -> Result<(), bollard::errors::Error> {
        self.docker
            .start_container(id, None::<StartContainerOptions>)
            .await
    }

    pub async fn stop(&self, id: &str) -> Result<(), bollard::errors::Error> {
        self.docker
            .stop_container(
                id,
                Some(StopContainerOptions {
                    t: Some(15),
                    signal: None,
                }),
            )
            .await
    }

    pub async fn restart(&self, id: &str) -> Result<(), bollard::errors::Error> {
        self.docker
            .restart_container(
                id,
                Some(RestartContainerOptions {
                    t: Some(15),
                    signal: None,
                }),
            )
            .await
    }

    /// Logzeilen; mit `follow` endlos.
    pub fn logs(
        &self,
        id: &str,
        tail: u32,
        follow: bool,
    ) -> impl Stream<Item = Result<LogLine, bollard::errors::Error>> + Send + 'static + use<> {
        let docker = self.docker.clone();
        let id = id.to_string();
        async_stream::stream! {
            let inner = docker.logs(
                &id,
                Some(LogsOptions {
                    follow,
                    stdout: true,
                    stderr: true,
                    timestamps: true,
                    tail: tail.to_string(),
                    since: 0,
                    until: 0,
                }),
            );
            futures::pin_mut!(inner);
            while let Some(item) = inner.next().await {
                yield item.map(log_line);
            }
        }
    }
}

fn log_line(out: LogOutput) -> LogLine {
    let (stream, bytes) = match out {
        LogOutput::StdErr { message } => ("stderr", message),
        LogOutput::StdOut { message } | LogOutput::Console { message } => ("stdout", message),
        LogOutput::StdIn { message } => ("stdin", message),
    };
    let text = String::from_utf8_lossy(&bytes);
    let text = text.trim_end_matches(['\n', '\r']);
    // Mit timestamps=true beginnt jede Zeile mit einem RFC-3339-Zeitstempel.
    match text.split_once(' ') {
        Some((ts, rest)) if ts.len() >= 20 && ts.as_bytes().get(4) == Some(&b'-') => LogLine {
            timestamp: Some(ts.to_string()),
            stream,
            line: rest.to_string(),
        },
        _ => LogLine {
            timestamp: None,
            stream,
            line: text.to_string(),
        },
    }
}

fn build_info(
    s: ContainerSummary,
    inspect: Option<ContainerInspectResponse>,
    stats: Option<ContainerStatsResponse>,
) -> ContainerInfo {
    let id = s.id.unwrap_or_default();
    let name = s
        .names
        .as_ref()
        .and_then(|n| n.first())
        .map(|n| n.trim_start_matches('/').to_string())
        .unwrap_or_else(|| short(&id));
    let labels = s.labels.unwrap_or_default();
    let ports = s
        .ports
        .unwrap_or_default()
        .into_iter()
        .map(|p| PortMapping {
            host_ip: p.ip.filter(|i| !i.is_empty()),
            host_port: p.public_port,
            container_port: p.private_port,
            protocol: p
                .typ
                .map(|t| t.to_string())
                .filter(|t| !t.is_empty())
                .unwrap_or_else(|| "tcp".into()),
        })
        .collect();

    let state_obj = inspect.as_ref().and_then(|i| i.state.as_ref());
    let health = state_obj
        .and_then(|st| st.health.as_ref())
        .and_then(|h| h.status.as_ref())
        .map(|s| s.to_string())
        .filter(|s| !s.is_empty() && s != "none");
    let failing = state_obj
        .and_then(|st| st.health.as_ref())
        .and_then(|h| h.failing_streak);
    let started_at = state_obj
        .and_then(|st| st.started_at.clone())
        .filter(|s| !s.starts_with("0001-"));
    let finished_at = state_obj
        .and_then(|st| st.finished_at.clone())
        .filter(|s| !s.starts_with("0001-"));
    let state = s
        .state
        .map(|st| st.to_string())
        .filter(|st| !st.is_empty())
        .unwrap_or_else(|| "unknown".into());
    let uptime_secs = if state == "running" {
        started_at
            .as_deref()
            .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
            .map(|t| (chrono::Utc::now() - t.with_timezone(&chrono::Utc)).num_seconds())
    } else {
        None
    };

    let (cpu_percent, memory_bytes, memory_limit_bytes) =
        stats.map(resource_usage).unwrap_or_default();

    ContainerInfo {
        short_id: short(&id),
        id,
        name,
        image: s.image.unwrap_or_default(),
        image_id: s.image_id.unwrap_or_default(),
        status_text: s.status.unwrap_or_default(),
        created_at: s
            .created
            .and_then(|c| chrono::DateTime::from_timestamp(c, 0))
            .map(crate::db::ts),
        started_at,
        finished_at,
        exit_code: state_obj.and_then(|st| st.exit_code),
        oom_killed: state_obj.and_then(|st| st.oom_killed).unwrap_or(false),
        uptime_secs,
        ports,
        health,
        health_failing_streak: failing,
        restart_count: inspect.as_ref().and_then(|i| i.restart_count).unwrap_or(0),
        cpu_percent,
        memory_bytes,
        memory_limit_bytes,
        systemd_unit: labels.get("PODMAN_SYSTEMD_UNIT").cloned(),
        pod: labels.get("io.podman.pod.name").cloned(),
        labels,
        zombie: None,
        state,
    }
}

fn resource_usage(st: ContainerStatsResponse) -> (Option<f64>, Option<u64>, Option<u64>) {
    let cpu = (|| {
        let cur = st.cpu_stats.as_ref()?;
        let pre = st.precpu_stats.as_ref()?;
        let total = cur.cpu_usage.as_ref()?.total_usage?;
        let pre_total = pre.cpu_usage.as_ref()?.total_usage?;
        let sys = cur.system_cpu_usage?;
        let pre_sys = pre.system_cpu_usage?;
        let cpus = f64::from(cur.online_cpus.unwrap_or(1).max(1));
        let cpu_delta = total.checked_sub(pre_total)? as f64;
        let sys_delta = sys.checked_sub(pre_sys)? as f64;
        (sys_delta > 0.0).then(|| (cpu_delta / sys_delta) * cpus * 100.0)
    })();
    let mem = st.memory_stats.as_ref().and_then(|m| {
        let usage = m.usage?;
        // cgroup v2: inactive_file; v1: total_inactive_file bzw. cache.
        let cache = m.stats.as_ref().and_then(|s| {
            s.get("inactive_file")
                .or_else(|| s.get("total_inactive_file"))
                .copied()
        });
        Some(usage.saturating_sub(cache.unwrap_or(0)))
    });
    let limit = st
        .memory_stats
        .as_ref()
        .and_then(|m| m.limit)
        .filter(|l| *l > 0 && *l < u64::MAX / 2);
    (cpu.map(|c| (c * 10.0).round() / 10.0), mem, limit)
}

/// Neustarts innerhalb von [`RESTART_WINDOW_MINUTES`], ab denen ein
/// Container als Restart-Schleife gilt.
pub const RESTART_LOOP_THRESHOLD: i64 = 3;
pub const RESTART_WINDOW_MINUTES: i64 = 15;

pub fn detect_zombie(c: &ContainerInfo, restarts_in_window: i64) -> Option<ZombieReason> {
    if c.state == "restarting" {
        return Some(ZombieReason::Restarting);
    }
    if restarts_in_window >= RESTART_LOOP_THRESHOLD {
        return Some(ZombieReason::RestartLoop {
            restarts: restarts_in_window,
            window_minutes: RESTART_WINDOW_MINUTES,
        });
    }
    if c.state == "running" && c.health.as_deref() == Some("unhealthy") {
        return Some(ZombieReason::Unhealthy {
            failing_streak: c.health_failing_streak.unwrap_or(0),
        });
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(state: &str, health: Option<&str>) -> ContainerInfo {
        ContainerInfo {
            id: "a".repeat(64),
            short_id: "a".repeat(12),
            name: "web".into(),
            image: "img".into(),
            image_id: String::new(),
            state: state.into(),
            status_text: String::new(),
            created_at: None,
            started_at: None,
            finished_at: None,
            exit_code: None,
            oom_killed: false,
            uptime_secs: None,
            ports: vec![],
            health: health.map(str::to_string),
            health_failing_streak: Some(4),
            restart_count: 0,
            cpu_percent: None,
            memory_bytes: None,
            memory_limit_bytes: None,
            systemd_unit: None,
            pod: None,
            labels: HashMap::new(),
            zombie: None,
        }
    }

    #[test]
    fn zombie_rules() {
        assert_eq!(detect_zombie(&info("running", Some("healthy")), 0), None);
        assert!(matches!(
            detect_zombie(&info("running", Some("unhealthy")), 0),
            Some(ZombieReason::Unhealthy { failing_streak: 4 })
        ));
        assert!(matches!(
            detect_zombie(&info("running", None), 3),
            Some(ZombieReason::RestartLoop { restarts: 3, .. })
        ));
        assert_eq!(
            detect_zombie(&info("restarting", None), 0),
            Some(ZombieReason::Restarting)
        );
        assert_eq!(detect_zombie(&info("exited", Some("unhealthy")), 0), None);
    }

    #[test]
    fn log_line_timestamp_split() {
        let l = log_line(LogOutput::StdErr {
            message: "2026-11-28T10:00:00.123456789Z hello world\n".into(),
        });
        assert_eq!(l.stream, "stderr");
        assert_eq!(
            l.timestamp.as_deref(),
            Some("2026-11-28T10:00:00.123456789Z")
        );
        assert_eq!(l.line, "hello world");
        let l = log_line(LogOutput::StdOut {
            message: "no timestamp here".into(),
        });
        assert_eq!(l.timestamp, None);
    }
}
