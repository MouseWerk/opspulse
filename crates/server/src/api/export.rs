//! Export für Dashboards und Monitoring (z. B. Kalzit, Grafana, Prometheus).
//!
//! Alle Antworten sind flach: Arrays aus Objekten mit einfachen Werten
//! (Zahlen, Texte, Wahrheitswerte, Zeitstempel). Ein Dashboard-Werkzeug kann
//! sie ohne Umformung als Tabelle oder Zeitreihe lesen. Zahlen sind gerundet
//! und tragen ihre Einheit im Feldnamen (`_percent`, `_gib`, `_mib`, `_hours`).
//!
//! Zugriff mit einem API-Token mit Scope `read` (Rolle Betrachter genügt).

use axum::Json;
use axum::extract::State;
use axum::http::header;
use axum::response::IntoResponse;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::auth::CurrentUser;
use crate::db;
use crate::error::{ApiError, ApiQuery, ApiResult};
use crate::state::AppState;

const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
const MIB: f64 = 1024.0 * 1024.0;

fn r1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

fn r2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

fn pct(part: f64, total: f64) -> f64 {
    if total > 0.0 {
        r1(part / total * 100.0)
    } else {
        0.0
    }
}

fn minutes_since(ts: Option<&str>) -> Option<i64> {
    ts.and_then(db::parse_ts)
        .map(|t| (chrono::Utc::now() - t).num_minutes())
}

/// Kennzahlen des Hosts und aller Module in einem Objekt.
pub async fn summary(State(app): State<AppState>, _u: CurrentUser) -> ApiResult<Json<Value>> {
    let metrics = match app.cache.metrics.read().await.clone() {
        Some(m) => Some(m),
        None => app.agent.host_metrics().await.ok(),
    };
    let info = app.cache.info.read().await.clone();
    let count = |sql: &'static str| {
        let db = app.db.clone();
        async move { sqlx::query_scalar::<_, i64>(sql).fetch_one(&db).await }
    };

    let (containers_total, containers_running, containers_unhealthy) = match &app.podman {
        Some(p) => {
            let s = p.snapshot().await;
            (
                Some(s.containers.len() as i64),
                Some(s.containers.iter().filter(|c| c.state == "running").count() as i64),
                Some(s.containers.iter().filter(|c| c.zombie.is_some()).count() as i64),
            )
        }
        None => (None, None, None),
    };

    let update: Option<(i64, i64, i64, String)> = sqlx::query_as(
        "SELECT pending_count, security_count, reboot_required, checked_at FROM update_reports
         ORDER BY checked_at DESC LIMIT 1",
    )
    .fetch_optional(&app.db)
    .await?;
    let tls_min_days: Option<String> = sqlx::query_scalar(
        "SELECT MIN(last_not_after) FROM tls_endpoints WHERE enabled = 1 AND last_not_after IS NOT NULL",
    )
    .fetch_one(&app.db)
    .await?;

    let (cpu, load1, mem_pct, mem_used, mem_total, swap_pct, root_pct) = match &metrics {
        Some(m) => {
            let root = m.disks.iter().find(|d| d.mount_point == "/").map(|d| {
                pct(
                    d.total_bytes.saturating_sub(d.available_bytes) as f64,
                    d.total_bytes as f64,
                )
            });
            (
                Some(r1(f64::from(m.cpu.usage_percent))),
                Some(r2(m.cpu.load_average.one)),
                Some(pct(m.memory.used_bytes as f64, m.memory.total_bytes as f64)),
                Some(r1(m.memory.used_bytes as f64 / GIB)),
                Some(r1(m.memory.total_bytes as f64 / GIB)),
                Some(pct(
                    m.memory.swap_used_bytes as f64,
                    m.memory.swap_total_bytes as f64,
                )),
                root,
            )
        }
        None => (None, None, None, None, None, None, None),
    };

    Ok(Json(json!({
        "collected_at": metrics.as_ref().map(|m| db::ts(m.collected_at)),
        "hostname": info.as_ref().map(|i| i.hostname.clone()),
        "distro": info.as_ref().map(|i| i.distro.pretty_name.clone()),
        "kernel": info.as_ref().map(|i| i.distro.kernel_release.clone()),
        "uptime_hours": info.as_ref().map(|i| r1(i.uptime_secs as f64 / 3600.0)),
        "agent_reachable": app.cache.agent_reachable.load(std::sync::atomic::Ordering::Relaxed),
        "cpu_percent": cpu,
        "load_1": load1,
        "memory_used_percent": mem_pct,
        "memory_used_gib": mem_used,
        "memory_total_gib": mem_total,
        "swap_used_percent": swap_pct,
        "root_disk_used_percent": root_pct,
        "containers_total": containers_total,
        "containers_running": containers_running,
        "containers_unhealthy": containers_unhealthy,
        "alerts_critical": count("SELECT COUNT(*) FROM alerts WHERE state = 'firing' AND severity = 'critical'").await?,
        "alerts_warning": count("SELECT COUNT(*) FROM alerts WHERE state = 'firing' AND severity = 'warning'").await?,
        "alerts_info": count("SELECT COUNT(*) FROM alerts WHERE state = 'firing' AND severity = 'info'").await?,
        "heartbeats_total": count("SELECT COUNT(*) FROM heartbeats").await?,
        "heartbeats_failing": count("SELECT COUNT(*) FROM heartbeats WHERE status IN ('late', 'down', 'failed')").await?,
        "tls_endpoints": count("SELECT COUNT(*) FROM tls_endpoints WHERE enabled = 1").await?,
        "tls_problems": count("SELECT COUNT(*) FROM tls_endpoints WHERE enabled = 1 AND last_status NOT IN ('ok', 'unknown')").await?,
        "tls_min_days_left": tls_min_days.as_deref().and_then(db::parse_ts).map(|t| (t - chrono::Utc::now()).num_days()),
        "drift_changed": count("SELECT COUNT(*) FROM drift_watches WHERE enabled = 1 AND last_status IN ('drifted', 'missing')").await?,
        "updates_pending": update.as_ref().map(|u| u.0),
        "updates_security": update.as_ref().map(|u| u.1),
        "reboot_required": update.as_ref().map(|u| u.2 != 0),
        "updates_checked_at": update.map(|u| u.3),
    })))
}

#[derive(Deserialize)]
pub struct HoursQuery {
    hours: Option<i64>,
}

/// Verlauf der Host-Werte, verdichtet auf höchstens ~720 Punkte.
pub async fn metrics(
    State(app): State<AppState>,
    _u: CurrentUser,
    ApiQuery(q): ApiQuery<HoursQuery>,
) -> ApiResult<Json<Value>> {
    let hours = q.hours.unwrap_or(24).clamp(1, 24 * 30);
    let since = db::ts(chrono::Utc::now() - chrono::Duration::hours(hours));
    let bucket = (hours * 3600 / 720).max(60);
    let rows: Vec<(String, f64, f64, f64, f64, f64, f64)> = sqlx::query_as(
        "SELECT MIN(sampled_at), AVG(cpu_percent), AVG(load_1), AVG(memory_used_bytes),
                CAST(MAX(memory_total_bytes) AS REAL), AVG(swap_used_bytes), CAST(MAX(swap_total_bytes) AS REAL)
         FROM metric_samples WHERE sampled_at >= ?
         GROUP BY CAST(strftime('%s', sampled_at) AS INTEGER) / ? ORDER BY 1",
    )
    .bind(&since)
    .bind(bucket)
    .fetch_all(&app.db)
    .await?;
    Ok(Json(Value::Array(
        rows.into_iter()
            .map(|(t, cpu, load, mu, mt, su, st)| {
                json!({
                    "time": t,
                    "cpu_percent": r1(cpu),
                    "load_1": r2(load),
                    "memory_used_percent": pct(mu, mt),
                    "memory_used_gib": r1(mu / GIB),
                    "swap_used_percent": pct(su, st),
                })
            })
            .collect(),
    )))
}

/// Belegung je Dateisystem (ohne Pseudo-Dateisysteme).
pub async fn disks(State(app): State<AppState>, _u: CurrentUser) -> ApiResult<Json<Value>> {
    let m = match app.cache.metrics.read().await.clone() {
        Some(m) => m,
        None => app.agent.host_metrics().await?,
    };
    Ok(Json(Value::Array(
        m.disks
            .iter()
            .map(|d| {
                let used = d.total_bytes.saturating_sub(d.available_bytes) as f64;
                json!({
                    "mount": d.mount_point,
                    "device": d.device,
                    "fs_type": d.fs_type,
                    "used_percent": pct(used, d.total_bytes as f64),
                    "used_gib": r1(used / GIB),
                    "total_gib": r1(d.total_bytes as f64 / GIB),
                    "read_only": d.read_only,
                })
            })
            .collect(),
    )))
}

pub async fn containers(State(app): State<AppState>, _u: CurrentUser) -> ApiResult<Json<Value>> {
    let p = app
        .podman
        .as_ref()
        .ok_or_else(|| ApiError::Unavailable("the container module is disabled".into()))?;
    let s = p.snapshot().await;
    Ok(Json(Value::Array(
        s.containers
            .iter()
            .map(|c| {
                json!({
                    "name": c.name,
                    "image": c.image,
                    "state": c.state,
                    "running": c.state == "running",
                    "health": c.health,
                    "unhealthy": c.zombie.is_some(),
                    "problem": c.zombie.as_ref().map(|z| match z {
                        crate::podman::ZombieReason::Unhealthy { .. } => "unhealthy",
                        crate::podman::ZombieReason::RestartLoop { .. } => "restart_loop",
                        crate::podman::ZombieReason::Restarting => "restarting",
                    }),
                    "cpu_percent": c.cpu_percent,
                    "memory_mib": c.memory_bytes.map(|b| r1(b as f64 / MIB)),
                    "restart_count": c.restart_count,
                    "uptime_hours": c.uptime_secs.map(|s| r1(s as f64 / 3600.0)),
                    "ports": c.ports.iter()
                        .filter_map(|p| p.host_port.map(|h| format!("{h}->{}/{}", p.container_port, p.protocol)))
                        .collect::<Vec<_>>().join(", "),
                })
            })
            .collect(),
    )))
}

pub async fn heartbeats(State(app): State<AppState>, _u: CurrentUser) -> ApiResult<Json<Value>> {
    let rows: Vec<(String, String, i64, Option<String>, Option<String>, Option<i64>)> = sqlx::query_as(
        "SELECT name, status, interval_seconds, last_ping_at, next_due_at, last_exit_code FROM heartbeats ORDER BY name",
    )
    .fetch_all(&app.db)
    .await?;
    Ok(Json(Value::Array(
        rows.into_iter()
            .map(|(name, status, interval, last, next, code)| {
                json!({
                    "name": name,
                    "status": status,
                    "ok": status == "up",
                    "interval_minutes": interval / 60,
                    "last_ping_at": last,
                    "minutes_since_ping": minutes_since(last.as_deref()),
                    "next_due_at": next,
                    "last_exit_code": code,
                })
            })
            .collect(),
    )))
}

pub async fn tls(State(app): State<AppState>, _u: CurrentUser) -> ApiResult<Json<Value>> {
    let rows: Vec<(String, String, i64, String, Option<String>, Option<String>, Option<String>)> = sqlx::query_as(
        "SELECT name, host, port, last_status, last_not_after, last_checked_at, last_error FROM tls_endpoints
         WHERE enabled = 1 ORDER BY last_not_after IS NULL, last_not_after",
    )
    .fetch_all(&app.db)
    .await?;
    Ok(Json(Value::Array(
        rows.into_iter()
            .map(|(name, host, port, status, not_after, checked, error)| {
                json!({
                    "name": name,
                    "host": host,
                    "port": port,
                    "status": status,
                    "ok": status == "ok",
                    "days_left": not_after.as_deref().and_then(db::parse_ts).map(|t| (t - chrono::Utc::now()).num_days()),
                    "not_after": not_after,
                    "checked_at": checked,
                    "error": error,
                })
            })
            .collect(),
    )))
}

#[derive(Deserialize)]
pub struct AlertQuery {
    /// `firing` (Standard), `resolved` oder `all`.
    state: Option<String>,
}

pub async fn alerts(
    State(app): State<AppState>,
    _u: CurrentUser,
    ApiQuery(q): ApiQuery<AlertQuery>,
) -> ApiResult<Json<Value>> {
    let state = q.state.as_deref().unwrap_or("firing");
    if !matches!(state, "firing" | "resolved" | "all") {
        return Err(ApiError::bad_request(
            "state must be firing, resolved or all",
        ));
    }
    let rows: Vec<(String, String, String, String, String, String, Option<String>, Option<String>)> =
        sqlx::query_as(
            "SELECT severity, source_type, title, message, state, first_fired_at, resolved_at, acknowledged_at
             FROM alerts WHERE (? = 'all' OR state = ?)
             ORDER BY CASE severity WHEN 'critical' THEN 0 WHEN 'warning' THEN 1 ELSE 2 END, first_fired_at DESC
             LIMIT 500",
        )
        .bind(state)
        .bind(state)
        .fetch_all(&app.db)
        .await?;
    Ok(Json(Value::Array(
        rows.into_iter()
            .map(|(sev, src, title, msg, st, first, resolved, ack)| {
                json!({
                    "severity": sev,
                    "source": src,
                    "title": title,
                    "message": msg,
                    "state": st,
                    "since": first,
                    "age_minutes": minutes_since(Some(&first)),
                    "resolved_at": resolved,
                    "acknowledged": ack.is_some(),
                })
            })
            .collect(),
    )))
}

pub async fn drift(State(app): State<AppState>, _u: CurrentUser) -> ApiResult<Json<Value>> {
    let rows: Vec<(String, String, String, Option<String>, Option<String>)> = sqlx::query_as(
        "SELECT path, label, last_status, last_changed_at, last_checked_at FROM drift_watches WHERE enabled = 1 ORDER BY path",
    )
    .fetch_all(&app.db)
    .await?;
    Ok(Json(Value::Array(
        rows.into_iter()
            .map(|(path, label, status, changed, checked)| {
                json!({ "path": path, "label": label, "status": status, "ok": status == "in_sync",
                        "last_changed_at": changed, "checked_at": checked })
            })
            .collect(),
    )))
}

/// Ausstehende Pakete aus dem letzten Update-Bericht.
pub async fn updates(State(app): State<AppState>, _u: CurrentUser) -> ApiResult<Json<Value>> {
    let report: Option<String> =
        sqlx::query_scalar("SELECT report FROM update_reports ORDER BY checked_at DESC LIMIT 1")
            .fetch_optional(&app.db)
            .await?;
    let Some(report) = report.and_then(|r| serde_json::from_str::<Value>(&r).ok()) else {
        return Ok(Json(json!([])));
    };
    let list = report["updates"].as_array().cloned().unwrap_or_default();
    Ok(Json(Value::Array(
        list.into_iter()
            .map(|u| {
                json!({
                    "package": u["name"],
                    "available_version": u["available_version"],
                    "installed_version": u["installed_version"],
                    "security": u["security"],
                    "advisory": u["advisory"],
                    "severity": u["severity"],
                    "repository": u["repository"],
                })
            })
            .collect(),
    )))
}

// --- Prometheus ---------------------------------------------------------------

fn label(v: &str) -> String {
    v.replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
}

struct Prom(String);

impl Prom {
    fn family(&mut self, name: &str, help: &str) {
        self.0
            .push_str(&format!("# HELP {name} {help}\n# TYPE {name} gauge\n"));
    }

    fn sample(&mut self, name: &str, labels: &[(&str, &str)], value: f64) {
        if !value.is_finite() {
            return;
        }
        self.0.push_str(name);
        if !labels.is_empty() {
            let l: Vec<String> = labels
                .iter()
                .map(|(k, v)| format!("{k}=\"{}\"", label(v)))
                .collect();
            self.0.push_str(&format!("{{{}}}", l.join(",")));
        }
        self.0.push_str(&format!(" {value}\n"));
    }
}

/// Prometheus-Textformat (Version 0.0.4) zum Scrapen.
pub async fn prometheus(
    State(app): State<AppState>,
    _u: CurrentUser,
) -> ApiResult<impl IntoResponse> {
    let mut p = Prom(String::new());
    p.family(
        "opspulse_agent_up",
        "1 if the host agent answered the last request.",
    );
    p.sample(
        "opspulse_agent_up",
        &[],
        if app
            .cache
            .agent_reachable
            .load(std::sync::atomic::Ordering::Relaxed)
        {
            1.0
        } else {
            0.0
        },
    );

    if let Some(m) = app.cache.metrics.read().await.clone() {
        p.family("opspulse_cpu_usage_percent", "Host CPU usage.");
        p.sample(
            "opspulse_cpu_usage_percent",
            &[],
            f64::from(m.cpu.usage_percent),
        );
        p.family("opspulse_load1", "Host load average over one minute.");
        p.sample("opspulse_load1", &[], m.cpu.load_average.one);
        p.family("opspulse_memory_used_bytes", "Host memory in use.");
        p.sample(
            "opspulse_memory_used_bytes",
            &[],
            m.memory.used_bytes as f64,
        );
        p.family("opspulse_memory_total_bytes", "Host memory size.");
        p.sample(
            "opspulse_memory_total_bytes",
            &[],
            m.memory.total_bytes as f64,
        );
        p.family("opspulse_swap_used_bytes", "Host swap in use.");
        p.sample(
            "opspulse_swap_used_bytes",
            &[],
            m.memory.swap_used_bytes as f64,
        );
        p.family(
            "opspulse_disk_used_ratio",
            "Used share of a filesystem (0..1).",
        );
        for d in &m.disks {
            if d.total_bytes > 0 {
                let used = d.total_bytes.saturating_sub(d.available_bytes) as f64;
                p.sample(
                    "opspulse_disk_used_ratio",
                    &[("mount", &d.mount_point)],
                    used / d.total_bytes as f64,
                );
            }
        }
    }

    if let Some(pm) = &app.podman {
        let s = pm.snapshot().await;
        p.family(
            "opspulse_container_running",
            "1 if the container is running.",
        );
        for c in &s.containers {
            p.sample(
                "opspulse_container_running",
                &[("name", &c.name)],
                if c.state == "running" { 1.0 } else { 0.0 },
            );
        }
        p.family(
            "opspulse_container_unhealthy",
            "1 if the container is unhealthy or restarting in a loop.",
        );
        for c in &s.containers {
            p.sample(
                "opspulse_container_unhealthy",
                &[("name", &c.name)],
                if c.zombie.is_some() { 1.0 } else { 0.0 },
            );
        }
        p.family("opspulse_container_cpu_percent", "Container CPU usage.");
        for c in &s.containers {
            if let Some(v) = c.cpu_percent {
                p.sample("opspulse_container_cpu_percent", &[("name", &c.name)], v);
            }
        }
        p.family("opspulse_container_memory_bytes", "Container memory usage.");
        for c in &s.containers {
            if let Some(v) = c.memory_bytes {
                p.sample(
                    "opspulse_container_memory_bytes",
                    &[("name", &c.name)],
                    v as f64,
                );
            }
        }
        p.family("opspulse_container_restarts", "Container restart count.");
        for c in &s.containers {
            p.sample(
                "opspulse_container_restarts",
                &[("name", &c.name)],
                c.restart_count as f64,
            );
        }
    }

    let hb: Vec<(String, String, Option<String>)> =
        sqlx::query_as("SELECT name, status, last_ping_at FROM heartbeats")
            .fetch_all(&app.db)
            .await?;
    p.family(
        "opspulse_heartbeat_up",
        "1 if the heartbeat is up, 0 if late, down or failed (new and paused are omitted).",
    );
    for (name, status, _) in &hb {
        if status != "new" && status != "paused" {
            p.sample(
                "opspulse_heartbeat_up",
                &[("name", name)],
                if status == "up" { 1.0 } else { 0.0 },
            );
        }
    }
    p.family(
        "opspulse_heartbeat_seconds_since_ping",
        "Seconds since the last ping.",
    );
    for (name, _, last) in &hb {
        if let Some(t) = last.as_deref().and_then(db::parse_ts) {
            p.sample(
                "opspulse_heartbeat_seconds_since_ping",
                &[("name", name)],
                (chrono::Utc::now() - t).num_seconds() as f64,
            );
        }
    }

    let tls: Vec<(String, i64, String, Option<String>)> = sqlx::query_as(
        "SELECT host, port, last_status, last_not_after FROM tls_endpoints WHERE enabled = 1",
    )
    .fetch_all(&app.db)
    .await?;
    p.family(
        "opspulse_tls_days_left",
        "Days until the certificate expires.",
    );
    for (host, port, _, na) in &tls {
        if let Some(t) = na.as_deref().and_then(db::parse_ts) {
            let port = port.to_string();
            p.sample(
                "opspulse_tls_days_left",
                &[("host", host), ("port", &port)],
                (t - chrono::Utc::now()).num_seconds() as f64 / 86_400.0,
            );
        }
    }
    p.family("opspulse_tls_ok", "1 if the last TLS check was fine.");
    for (host, port, status, _) in &tls {
        let port = port.to_string();
        p.sample(
            "opspulse_tls_ok",
            &[("host", host), ("port", &port)],
            if status == "ok" { 1.0 } else { 0.0 },
        );
    }

    let alerts: Vec<(String, i64)> = sqlx::query_as(
        "SELECT severity, COUNT(*) FROM alerts WHERE state = 'firing' GROUP BY severity",
    )
    .fetch_all(&app.db)
    .await?;
    p.family("opspulse_alerts_firing", "Open alerts by severity.");
    for sev in ["info", "warning", "critical"] {
        let n = alerts
            .iter()
            .find(|(s, _)| s == sev)
            .map(|(_, n)| *n)
            .unwrap_or(0);
        p.sample("opspulse_alerts_firing", &[("severity", sev)], n as f64);
    }

    let upd: Option<(i64, i64, i64)> = sqlx::query_as(
        "SELECT pending_count, security_count, reboot_required FROM update_reports ORDER BY checked_at DESC LIMIT 1",
    )
    .fetch_optional(&app.db)
    .await?;
    if let Some((pending, security, reboot)) = upd {
        p.family("opspulse_updates_pending", "Pending package updates.");
        p.sample("opspulse_updates_pending", &[], pending as f64);
        p.family("opspulse_updates_security", "Pending security updates.");
        p.sample("opspulse_updates_security", &[], security as f64);
        p.family("opspulse_reboot_required", "1 if the host needs a reboot.");
        p.sample("opspulse_reboot_required", &[], reboot as f64);
    }

    Ok((
        [(
            header::CONTENT_TYPE,
            "text/plain; version=0.0.4; charset=utf-8",
        )],
        p.0,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prometheus_escaping_and_format() {
        let mut p = Prom(String::new());
        p.family("m", "help");
        p.sample("m", &[("name", "a\"b\\c")], 1.5);
        p.sample("m", &[], f64::NAN);
        assert_eq!(
            p.0,
            "# HELP m help\n# TYPE m gauge\nm{name=\"a\\\"b\\\\c\"} 1.5\n"
        );
    }

    #[test]
    fn rounding() {
        assert_eq!(pct(1.0, 3.0), 33.3);
        assert_eq!(pct(1.0, 0.0), 0.0);
        assert_eq!(r2(1.23456), 1.23);
    }
}
