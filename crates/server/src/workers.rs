//! Hintergrund-Worker: Telemetrie, Container, Heartbeats, TLS, Drift,
//! Zustellung, Updates, Aufräumen.
//!
//! Jeder Worker läuft in einer eigenen Task mit festem Takt und endet, wenn
//! das Shutdown-Signal kommt. Fehler werden geloggt; ein Worker stirbt nie an
//! einem einzelnen Fehlschlag.

use std::collections::HashMap;
use std::future::Future;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use chrono::Utc;
use futures::StreamExt;
use opspulse_shared::model::host::HostMetrics;
use opspulse_shared::model::packages::UpdateReport;
use opspulse_shared::model::systemd::{ActiveState, ListUnitsParams};
use opspulse_shared::names::{LinuxUserName, Scope, UnitName};
use opspulse_shared::{AgentRequest, AgentResponse};
use serde_json::json;
use tokio::sync::watch;

use crate::alerts::{AlertSpec, Severity};
use crate::db;
use crate::error::ApiError;
use crate::podman::{RESTART_WINDOW_MINUTES, ZombieReason};
use crate::relay::Deliverer;
use crate::settings::Settings;
use crate::state::{AppState, LiveEvent};

/// Startet alle Worker. Sie enden, sobald `shutdown` auf `true` wechselt.
pub fn spawn_all(
    app: AppState,
    shutdown: watch::Receiver<bool>,
) -> Vec<tokio::task::JoinHandle<()>> {
    let mut handles = Vec::new();
    let mut every =
        |name: &'static str,
         period: Duration,
         f: fn(AppState) -> futures::future::BoxFuture<'static, ()>| {
            let app = app.clone();
            let mut stop = shutdown.clone();
            handles.push(tokio::spawn(async move {
            let mut tick = tokio::time::interval(period);
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                tokio::select! {
                    _ = tick.tick() => {
                        let started = std::time::Instant::now();
                        f(app.clone()).await;
                        let ms = started.elapsed().as_millis() as u64;
                        if ms > period.as_millis() as u64 {
                            tracing::debug!(worker = name, ms, "worker run took longer than its period");
                        }
                    }
                    _ = stop.changed() => break,
                }
            }
            tracing::debug!(worker = name, "worker stopped");
        }));
        };

    every("telemetry", Duration::from_secs(5), |a| {
        Box::pin(telemetry(a))
    });
    every("host_info", Duration::from_secs(300), |a| {
        Box::pin(host_info(a))
    });
    every("containers", Duration::from_secs(15), |a| {
        Box::pin(containers(a))
    });
    every("heartbeats", Duration::from_secs(30), |a| {
        Box::pin(heartbeats(a))
    });
    every("tls", Duration::from_secs(60), |a| Box::pin(tls(a)));
    every("drift", Duration::from_secs(30), |a| Box::pin(drift(a)));
    every("deliveries", Duration::from_secs(5), |a| {
        Box::pin(deliveries(a))
    });
    every("reminders", Duration::from_secs(60), |a| {
        Box::pin(reminders(a))
    });
    every("units", Duration::from_secs(60), |a| Box::pin(units(a)));
    every("updates", Duration::from_secs(600), |a| {
        Box::pin(updates(a))
    });
    every("caddy_sync", Duration::from_secs(300), |a| {
        Box::pin(caddy_sync(a))
    });
    every("cleanup", Duration::from_secs(600), |a| {
        Box::pin(cleanup(a))
    });
    handles
}

async fn log_err<F, E>(what: &'static str, f: F)
where
    F: Future<Output = Result<(), E>>,
    E: std::fmt::Display,
{
    if let Err(e) = f.await {
        tracing::warn!(worker = what, error = %e, "worker run failed");
    }
}

// --- Telemetrie und Agent-Erreichbarkeit -----------------------------------------

static AGENT_FAILURES: AtomicU32 = AtomicU32::new(0);
static TICKS: AtomicU32 = AtomicU32::new(0);

async fn telemetry(app: AppState) {
    let tick = TICKS.fetch_add(1, Ordering::Relaxed);
    // Mit offenem Live-Stream alle 5 s, sonst alle 30 s (für die Verlaufsdaten reicht das).
    let sample_due = tick % 12 == 0;
    if !app.live.has_subscribers() && tick % 6 != 0 {
        return;
    }
    match app.agent.host_metrics().await {
        Ok(m) => {
            mark_agent(&app, true, None).await;
            *app.cache.metrics.write().await = Some(m.clone());
            app.live.publish(LiveEvent::Metrics(m.clone()));
            if sample_due {
                log_err("telemetry", store_sample(&app, &m)).await;
                log_err("disk", disk_alerts(&app, &m)).await;
            }
        }
        Err(e) => mark_agent(&app, false, Some(e.to_string())).await,
    }
}

async fn mark_agent(app: &AppState, ok: bool, error: Option<String>) {
    let was = app.cache.agent_reachable.swap(ok, Ordering::Relaxed);
    *app.cache.agent_error.write().await = error.clone();
    if was != ok {
        app.live.publish(LiveEvent::AgentStatus { reachable: ok });
        if ok {
            tracing::info!("host agent reachable");
        } else {
            tracing::warn!(error = ?error, "host agent not reachable");
        }
    }
    if ok {
        AGENT_FAILURES.store(0, Ordering::Relaxed);
        let _ = app.alerts.resolve("agent:unreachable").await;
    } else {
        let n = AGENT_FAILURES.fetch_add(1, Ordering::Relaxed) + 1;
        if n == 3 {
            let _ = app
                .alerts
                .fire(
                    AlertSpec::new(
                        "agent",
                        "host",
                        "agent:unreachable",
                        Severity::Critical,
                        "Host-Agent nicht erreichbar",
                    )
                    .message(format!(
                        "OpsPulse erreicht den Agent über {} nicht: {}",
                        app.cfg.agent_socket.display(),
                        error.unwrap_or_default()
                    )),
                    false,
                )
                .await;
        }
    }
}

async fn store_sample(app: &AppState, m: &HostMetrics) -> Result<(), sqlx::Error> {
    let disks: serde_json::Map<String, serde_json::Value> = m
        .disks
        .iter()
        .map(|d| {
            (
                d.mount_point.clone(),
                json!({ "used": d.total_bytes.saturating_sub(d.available_bytes), "total": d.total_bytes }),
            )
        })
        .collect();
    sqlx::query(
        "INSERT OR REPLACE INTO metric_samples (sampled_at, cpu_percent, load_1, memory_used_bytes, memory_total_bytes,
            swap_used_bytes, swap_total_bytes, disks) VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(db::ts(m.collected_at))
    .bind(f64::from(m.cpu.usage_percent))
    .bind(m.cpu.load_average.one)
    .bind(i64::try_from(m.memory.used_bytes).unwrap_or(i64::MAX))
    .bind(i64::try_from(m.memory.total_bytes).unwrap_or(i64::MAX))
    .bind(i64::try_from(m.memory.swap_used_bytes).unwrap_or(i64::MAX))
    .bind(i64::try_from(m.memory.swap_total_bytes).unwrap_or(i64::MAX))
    .bind(serde_json::Value::Object(disks).to_string())
    .execute(&app.db)
    .await?;
    Ok(())
}

const IGNORED_FS: [&str; 8] = [
    "squashfs", "tmpfs", "devtmpfs", "overlay", "iso9660", "ramfs", "efivarfs", "nsfs",
];

async fn disk_alerts(app: &AppState, m: &HostMetrics) -> Result<(), sqlx::Error> {
    let s = Settings::load(&app.db).await;
    let mut keep = Vec::new();
    for d in &m.disks {
        if IGNORED_FS.contains(&d.fs_type.as_str())
            || d.read_only
            || d.total_bytes < 256 * 1024 * 1024
        {
            continue;
        }
        let used = d.total_bytes.saturating_sub(d.available_bytes);
        let pct = (used as f64 / d.total_bytes as f64 * 100.0).round() as u8;
        let fp = format!("disk:{}", d.mount_point);
        let sev = if pct >= s.disk_critical_percent {
            Some(Severity::Critical)
        } else if pct >= s.disk_warn_percent {
            Some(Severity::Warning)
        } else {
            None
        };
        if let Some(sev) = sev {
            keep.push(fp.clone());
            app.alerts
                .fire(
                    AlertSpec::new(
                        "disk",
                        &d.mount_point,
                        fp,
                        sev,
                        format!("Platte {} zu {pct} % belegt", d.mount_point),
                    )
                    .message(format!(
                        "{} von {} GiB belegt ({}).",
                        used / (1 << 30),
                        d.total_bytes / (1 << 30),
                        d.device
                    ))
                    .labels(json!({ "mount": d.mount_point, "percent": pct })),
                    false,
                )
                .await?;
        }
    }
    app.alerts.resolve_prefix_except("disk:", &keep).await
}

async fn host_info(app: AppState) {
    match app.agent.host_info().await {
        Ok(info) => {
            *app.cache.info.write().await = Some(info);
            mark_agent(&app, true, None).await;
        }
        Err(e) => mark_agent(&app, false, Some(e.to_string())).await,
    }
}

// --- Container ---------------------------------------------------------------

/// Schnappschuss auffrischen, Beobachtungen speichern, Zombie-Alerts pflegen.
pub async fn refresh_containers(app: &AppState) {
    let Some(p) = &app.podman else {
        return;
    };
    let since = db::ts(Utc::now() - chrono::Duration::minutes(RESTART_WINDOW_MINUTES));
    let history: HashMap<String, i64> = sqlx::query_as::<_, (String, i64, i64)>(
        "SELECT name, MAX(restart_count) - MIN(restart_count), SUM(state = 'running')
         FROM container_observations WHERE observed_at >= ? GROUP BY name",
    )
    .bind(&since)
    .fetch_all(&app.db)
    .await
    .unwrap_or_default()
    .into_iter()
    .map(|(name, diff, starts)| (name, diff.max(starts - 1)))
    .collect();

    let before = p.snapshot().await;
    let snap = p.refresh(&history).await;
    if !snap.reachable {
        return;
    }

    let mut changed = before.containers.len() != snap.containers.len();
    for c in &snap.containers {
        let last: Option<(String, Option<String>, i64)> = sqlx::query_as(
            "SELECT state, health, restart_count FROM container_observations WHERE name = ? ORDER BY id DESC LIMIT 1",
        )
        .bind(&c.name)
        .fetch_optional(&app.db)
        .await
        .unwrap_or(None);
        let now_state = (c.state.clone(), c.health.clone(), c.restart_count);
        if last.as_ref() != Some(&now_state) {
            changed = true;
            let _ = sqlx::query(
                "INSERT INTO container_observations (container_id, name, image, state, health, restart_count, exit_code)
                 VALUES (?, ?, ?, ?, ?, ?, ?)",
            )
            .bind(&c.id)
            .bind(&c.name)
            .bind(&c.image)
            .bind(&c.state)
            .bind(&c.health)
            .bind(c.restart_count)
            .bind(c.exit_code)
            .execute(&app.db)
            .await;
        }
    }
    if changed {
        app.live.publish(LiveEvent::ContainersChanged);
    }

    let settings = Settings::load(&app.db).await;
    let mut keep = Vec::new();
    if settings.container_alerts {
        for c in &snap.containers {
            let Some(reason) = &c.zombie else { continue };
            let fp = format!("container:{}:zombie", c.name);
            keep.push(fp.clone());
            let (sev, title, msg) = match reason {
                ZombieReason::Unhealthy { failing_streak } => (
                    Severity::Warning,
                    format!("Container „{}“ ist unhealthy", c.name),
                    format!(
                        "Der Healthcheck schlägt seit {failing_streak} Durchläufen fehl, der Container läuft aber weiter."
                    ),
                ),
                ZombieReason::RestartLoop {
                    restarts,
                    window_minutes,
                } => (
                    Severity::Critical,
                    format!("Container „{}“ startet ständig neu", c.name),
                    format!("{restarts} Neustarts in {window_minutes} Minuten."),
                ),
                ZombieReason::Restarting => (
                    Severity::Critical,
                    format!("Container „{}“ hängt im Neustart", c.name),
                    String::new(),
                ),
            };
            let _ = app
                .alerts
                .fire(
                    AlertSpec::new("container", &c.name, fp, sev, title)
                        .message(msg)
                        .labels(json!({ "container": c.name, "image": c.image })),
                    false,
                )
                .await;
        }
    }
    let _ = app.alerts.resolve_prefix_except("container:", &keep).await;
}

async fn containers(app: AppState) {
    refresh_containers(&app).await;
}

// --- Heartbeats ----------------------------------------------------------------

async fn heartbeats(app: AppState) {
    log_err("heartbeats", check_heartbeats(&app)).await;
}

#[derive(sqlx::FromRow)]
struct DueHeartbeat {
    id: i64,
    name: String,
    status: String,
    grace_seconds: i64,
    next_due_at: String,
    max_runtime_seconds: Option<i64>,
    last_start_at: Option<String>,
}

pub async fn check_heartbeats(app: &AppState) -> Result<(), sqlx::Error> {
    let now = Utc::now();
    let rows: Vec<DueHeartbeat> = sqlx::query_as(
        "SELECT id, name, status, grace_seconds, next_due_at, max_runtime_seconds, last_start_at FROM heartbeats
         WHERE status IN ('up', 'late', 'failed', 'down') AND next_due_at IS NOT NULL",
    )
    .fetch_all(&app.db)
    .await?;
    for h in rows {
        let Some(due) = db::parse_ts(&h.next_due_at) else {
            continue;
        };
        let grace_end = due + chrono::Duration::seconds(h.grace_seconds);
        let new_status = if now < due {
            None
        } else if now < grace_end {
            (h.status == "up").then_some("late")
        } else {
            (h.status != "down").then_some("down")
        };
        if let Some(s) = new_status {
            sqlx::query("UPDATE heartbeats SET status = ? WHERE id = ?")
                .bind(s)
                .bind(h.id)
                .execute(&app.db)
                .await?;
            app.live.publish(LiveEvent::HeartbeatStatus {
                id: h.id,
                name: h.name.clone(),
                status: s.into(),
            });
            if s == "down" {
                let overdue = (now - due).num_minutes();
                app.alerts
                    .fire(
                        AlertSpec::new(
                            "heartbeat",
                            h.id,
                            format!("heartbeat:{}:missing", h.id),
                            Severity::Critical,
                            format!("Heartbeat „{}“ ausgeblieben", h.name),
                        )
                        .message(format!(
                            "Seit {overdue} Minuten überfällig (Grace-Zeit eingerechnet)."
                        ))
                        .labels(json!({ "heartbeat_id": h.id })),
                        false,
                    )
                    .await?;
            }
        }
        // Gestartet, aber nie fertig geworden.
        if let (Some(max), Some(start)) = (
            h.max_runtime_seconds,
            h.last_start_at.as_deref().and_then(db::parse_ts),
        ) {
            let fp = format!("heartbeat:{}:hung", h.id);
            if now - start > chrono::Duration::seconds(max) {
                app.alerts
                    .fire(
                        AlertSpec::new(
                            "heartbeat",
                            h.id,
                            fp,
                            Severity::Warning,
                            format!("Job „{}“ läuft zu lange", h.name),
                        )
                        .message(format!(
                            "Gestartet um {}, Höchstlaufzeit {} Minuten.",
                            start.format("%H:%M"),
                            max / 60
                        ))
                        .labels(json!({ "heartbeat_id": h.id })),
                        false,
                    )
                    .await?;
            }
        }
    }
    Ok(())
}

// --- TLS, Drift, Zustellung, Erinnerungen --------------------------------------------

async fn tls(app: AppState) {
    let due: Vec<i64> = match sqlx::query_scalar(
        "SELECT id FROM tls_endpoints WHERE enabled = 1 AND (next_check_at IS NULL OR next_check_at <= ?)
         ORDER BY next_check_at LIMIT 50",
    )
    .bind(db::now())
    .fetch_all(&app.db)
    .await
    {
        Ok(d) => d,
        Err(e) => {
            tracing::warn!(error = %e, "tls worker query failed");
            return;
        }
    };
    let app2 = app.clone();
    futures::stream::iter(due)
        .for_each_concurrent(4, |id| {
            let app = app2.clone();
            async move {
                if let Err(e) = crate::tls_check::check_endpoint(&app, id).await {
                    tracing::warn!(endpoint = id, error = %e, "tls check failed");
                }
            }
        })
        .await;
}

async fn drift(app: AppState) {
    if let Err(e) = crate::drift::check(&app, None).await {
        tracing::debug!(error = %e, "drift check skipped");
    }
}

async fn deliveries(app: AppState) {
    let d = Deliverer {
        db: app.db.clone(),
        http: app.http.clone(),
        secrets: app.secrets.clone(),
        public_url: app.cfg.public_url.clone(),
    };
    // Bis die Warteschlange leer ist, höchstens 10 Runden je Takt.
    for _ in 0..10 {
        match d.run_once(20).await {
            Ok(0) => break,
            Ok(_) => continue,
            Err(e) => {
                tracing::warn!(error = %e, "delivery worker failed");
                break;
            }
        }
    }
}

async fn reminders(app: AppState) {
    log_err("reminders", app.alerts.send_reminders()).await;
}

// --- Units ---------------------------------------------------------------------

async fn units(app: AppState) {
    log_err("units", check_units(&app)).await;
}

async fn check_units(app: &AppState) -> Result<(), sqlx::Error> {
    let settings = Settings::load(&app.db).await;
    let rows: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT scope_kind, scope_user, unit_name FROM managed_units WHERE alert_on_failed = 1",
    )
    .fetch_all(&app.db)
    .await?;
    let mut by_scope: HashMap<(String, String), Vec<UnitName>> = HashMap::new();
    for (k, u, n) in rows {
        if let Ok(name) = UnitName::parse(n) {
            by_scope.entry((k, u)).or_default().push(name);
        }
    }
    let mut keep = Vec::new();
    let mut complete = true;
    for ((kind, user), names) in by_scope {
        let scope = if kind == "user" {
            match LinuxUserName::parse(user.clone()) {
                Ok(u) => Scope::User { user: u },
                Err(_) => continue,
            }
        } else {
            Scope::System
        };
        let units = match app
            .agent
            .list_units(ListUnitsParams {
                scope,
                kinds: vec![],
                names,
            })
            .await
        {
            Ok(u) => u,
            Err(_) => {
                complete = false;
                continue;
            }
        };
        for u in units {
            if u.active_state == ActiveState::Failed && settings.unit_alerts {
                let fp = format!("unit:{kind}:{user}:{}", u.name);
                keep.push(fp.clone());
                app.alerts
                    .fire(
                        AlertSpec::new(
                            "unit",
                            &u.name,
                            fp,
                            Severity::Critical,
                            format!("Unit {} ist fehlgeschlagen", u.name),
                        )
                        .message(u.description.clone())
                        .labels(json!({ "unit": u.name, "scope": kind, "user": user })),
                        false,
                    )
                    .await?;
            }
        }
    }
    // Ohne vollständige Antwort nichts auflösen, sonst flattern Alerts.
    if complete {
        app.alerts.resolve_prefix_except("unit:", &keep).await?;
    }
    Ok(())
}

// --- Updates -------------------------------------------------------------------

async fn updates(app: AppState) {
    let s = Settings::load(&app.db).await;
    let last: Option<String> = sqlx::query_scalar(
        "SELECT checked_at FROM update_reports ORDER BY checked_at DESC LIMIT 1",
    )
    .fetch_optional(&app.db)
    .await
    .unwrap_or(None);
    let due = last
        .as_deref()
        .and_then(db::parse_ts)
        .is_none_or(|t| Utc::now() - t >= chrono::Duration::hours(i64::from(s.update_check_hours)));
    if due {
        if let Err(e) = run_update_check(&app, false).await {
            tracing::warn!(error = %e, "update check failed");
        }
    }
}

/// Fragt den Agent nach Updates, speichert den Bericht und pflegt die Alerts.
pub async fn run_update_check(app: &AppState, refresh: bool) -> Result<UpdateReport, ApiError> {
    let resp = app
        .agent
        .call(AgentRequest::UpdateCheck {
            refresh_metadata: refresh,
        })
        .await?;
    let AgentResponse::Updates(report) = resp else {
        return Err(crate::agent::AgentCallError::Protocol(
            "unexpected response to update_check".into(),
        )
        .into());
    };
    sqlx::query(
        "INSERT INTO update_reports (checked_at, manager, pending_count, security_count, reboot_required, report)
         VALUES (?, ?, ?, ?, ?, ?)",
    )
    .bind(db::ts(report.checked_at))
    .bind(match report.manager {
        opspulse_shared::model::packages::PackageManager::Dnf => "dnf",
        opspulse_shared::model::packages::PackageManager::Apt => "apt",
    })
    .bind(report.updates.len() as i64)
    .bind(i64::from(report.security_count))
    .bind(report.reboot.required)
    .bind(serde_json::to_string(&report).unwrap_or_default())
    .execute(&app.db)
    .await?;

    let settings = Settings::load(&app.db).await;
    if settings.update_alerts && report.security_count > 0 {
        app.alerts
            .fire(
                AlertSpec::new(
                    "updates",
                    "host",
                    "updates:security",
                    Severity::Warning,
                    format!("{} Sicherheitsupdates ausstehend", report.security_count),
                )
                .message(format!(
                    "Insgesamt {} Pakete aktualisierbar.",
                    report.updates.len()
                ))
                .labels(
                    json!({ "security": report.security_count, "total": report.updates.len() }),
                ),
                false,
            )
            .await?;
    } else {
        app.alerts.resolve("updates:security").await?;
    }
    if settings.update_alerts && report.reboot.required {
        app.alerts
            .fire(
                AlertSpec::new(
                    "reboot",
                    "host",
                    "reboot:required",
                    Severity::Warning,
                    "Neustart erforderlich",
                )
                .message(format!(
                    "Laufender Kernel: {}",
                    report.reboot.running_kernel
                ))
                .labels(json!({ "reasons": report.reboot.reasons })),
                false,
            )
            .await?;
    } else {
        app.alerts.resolve("reboot:required").await?;
    }
    Ok(report)
}

// --- Caddy-Abgleich und Aufräumen ------------------------------------------------------

async fn caddy_sync(app: AppState) {
    let status = match app.agent.caddy_status().await {
        Ok(s) => s,
        Err(_) => return,
    };
    if !status.installed {
        return;
    }
    if let Err(e) = crate::api::caddy_sync_host(&app).await {
        tracing::debug!(error = %e, "caddy sync skipped");
    }
}

async fn cleanup(app: AppState) {
    log_err("cleanup", run_cleanup(&app)).await;
}

pub async fn run_cleanup(app: &AppState) -> Result<(), sqlx::Error> {
    let now = Utc::now();
    let s = Settings::load(&app.db).await;
    let now_s = db::ts(now);

    // File-Drop: abgelaufene oder ausgeschöpfte Dateien.
    let expired: Vec<(i64, String, bool)> = sqlx::query_as(
        "SELECT id, storage_key, (expires_at <= ?) FROM file_drops WHERE deleted_at IS NULL
           AND (expires_at <= ? OR (max_downloads IS NOT NULL AND download_count >= max_downloads))",
    )
    .bind(&now_s)
    .bind(&now_s)
    .fetch_all(&app.db)
    .await?;
    for (id, key, by_time) in expired {
        crate::api::delete_drop_file(
            app,
            id,
            &key,
            if by_time { "expired" } else { "max_downloads" },
        )
        .await?;
    }
    // Verwaiste Upload-Reste älter als ein Tag.
    if let Ok(mut dir) = tokio::fs::read_dir(app.cfg.files_dir().join("tmp")).await {
        while let Ok(Some(entry)) = dir.next_entry().await {
            let old = entry
                .metadata()
                .await
                .ok()
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.elapsed().ok())
                .is_some_and(|age| age > Duration::from_secs(86_400));
            if old {
                let _ = tokio::fs::remove_file(entry.path()).await;
            }
        }
    }

    sqlx::query("DELETE FROM sessions WHERE expires_at <= ?")
        .bind(&now_s)
        .execute(&app.db)
        .await?;

    let metrics_cut = db::ts(now - chrono::Duration::days(i64::from(s.metrics_retention_days)));
    sqlx::query("DELETE FROM metric_samples WHERE sampled_at < ?")
        .bind(&metrics_cut)
        .execute(&app.db)
        .await?;
    sqlx::query("DELETE FROM container_observations WHERE observed_at < ?")
        .bind(&metrics_cut)
        .execute(&app.db)
        .await?;

    let hist_cut = db::ts(now - chrono::Duration::days(i64::from(s.history_retention_days)));
    sqlx::query("DELETE FROM heartbeat_pings WHERE received_at < ?")
        .bind(&hist_cut)
        .execute(&app.db)
        .await?;
    // Je Heartbeat höchstens 5000 Pings behalten.
    sqlx::query(
        "DELETE FROM heartbeat_pings WHERE id IN (
            SELECT id FROM (SELECT id, ROW_NUMBER() OVER (PARTITION BY heartbeat_id ORDER BY id DESC) AS rn
                            FROM heartbeat_pings) WHERE rn > 5000)",
    )
    .execute(&app.db)
    .await?;
    sqlx::query("DELETE FROM tls_checks WHERE checked_at < ?")
        .bind(&hist_cut)
        .execute(&app.db)
        .await?;
    sqlx::query("DELETE FROM delivery_attempts WHERE attempted_at < ?")
        .bind(&hist_cut)
        .execute(&app.db)
        .await?;
    sqlx::query(
        "DELETE FROM events WHERE received_at < ? AND NOT EXISTS (
            SELECT 1 FROM deliveries d WHERE d.event_id = events.id AND d.status IN ('pending', 'in_flight', 'failed'))",
    )
    .bind(&hist_cut)
    .execute(&app.db)
    .await?;
    sqlx::query("DELETE FROM alerts WHERE state = 'resolved' AND resolved_at < ?")
        .bind(&hist_cut)
        .execute(&app.db)
        .await?;
    sqlx::query("DELETE FROM update_reports WHERE checked_at < ?")
        .bind(&hist_cut)
        .execute(&app.db)
        .await?;
    Ok(())
}
