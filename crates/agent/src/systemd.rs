//! Systemd: System-Scope über D-Bus (zbus), User-Scope über
//! `systemctl --user --machine=<user>@.host` mit festen Argumenten.

use std::collections::HashMap;

use chrono::{DateTime, NaiveDateTime, Utc};
use opspulse_shared::model::systemd::{
    ActiveState, ListUnitsParams, TimerInfo, UnitAction, UnitActionResult, UnitStatus, UnitSummary,
};
use opspulse_shared::names::{Scope, UnitKind, UnitName};
use serde::Deserialize;
use zbus::zvariant::OwnedObjectPath;

use crate::config::{Config, Policy};
use crate::dbus;
use crate::error::{Error, Result};
use crate::exec::Cmd;

const SYSTEMD: &str = "org.freedesktop.systemd1";
const MANAGER_PATH: &str = "/org/freedesktop/systemd1";
const MANAGER_IFACE: &str = "org.freedesktop.systemd1.Manager";

/// Eigenschaften, die `UnitStatus` braucht (für `systemctl show`).
const STATUS_PROPERTIES: &str = "Id,Description,LoadState,ActiveState,SubState,UnitFileState,MainPID,ActiveEnterTimestamp,MemoryCurrent,CPUUsageNSec,TasksCurrent,NRestarts,Result,FragmentPath,SourcePath,NextElapseUSecRealtime,LastTriggerUSec,Unit,Persistent";
const SUMMARY_PROPERTIES: &str = "Id,Description,LoadState,ActiveState,SubState,UnitFileState";

type UnitTuple = (
    String,
    String,
    String,
    String,
    String,
    String,
    OwnedObjectPath,
    u32,
    String,
    OwnedObjectPath,
);

pub fn available() -> bool {
    std::path::Path::new("/run/systemd/system").is_dir()
}

fn require_systemd() -> Result<()> {
    if available() {
        Ok(())
    } else {
        Err(Error::unsupported("this host does not run systemd"))
    }
}

/// `--machine=`-Argument für den User-Scope.
fn machine_arg(user: &str) -> String {
    format!("--machine={user}@.host")
}

fn user_systemctl(cfg: &Config, user: &str) -> Cmd {
    Cmd::new("systemctl", cfg.limits.command_timeout()).args([
        "--user".to_string(),
        machine_arg(user),
        "--no-pager".to_string(),
    ])
}

fn failed(what: &str, out: &crate::exec::Output) -> Error {
    Error::command_failed(
        format!("{what} failed: {}", out.stderr_text().trim()),
        Some(serde_json::json!({ "exit_code": out.status, "stderr": out.stderr_text() })),
    )
}

// --- Parser (rein) ----------------------------------------------------------

/// `Key=Value`-Blöcke von `systemctl show`, getrennt durch Leerzeilen.
pub fn parse_show(text: &str) -> Vec<HashMap<String, String>> {
    let mut blocks = Vec::new();
    let mut cur: HashMap<String, String> = HashMap::new();
    for line in text.lines() {
        if line.trim().is_empty() {
            if !cur.is_empty() {
                blocks.push(std::mem::take(&mut cur));
            }
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            cur.insert(k.to_string(), v.to_string());
        }
    }
    if !cur.is_empty() {
        blocks.push(cur);
    }
    blocks
}

/// Zeitstempel aus D-Bus (Mikrosekunden) oder `systemctl show --timestamp=...`.
pub fn parse_timestamp(s: &str) -> Option<DateTime<Utc>> {
    let s = s.trim();
    if s.is_empty() || s == "n/a" {
        return None;
    }
    if s.bytes().all(|b| b.is_ascii_digit()) {
        let us: i64 = s.parse().ok()?;
        if us == 0 || us == i64::MAX || s.len() > 18 {
            return None;
        }
        return DateTime::from_timestamp_micros(us);
    }
    if let Some(secs) = s.strip_prefix('@') {
        return DateTime::from_timestamp(secs.split('.').next()?.parse().ok()?, 0);
    }
    let text = s.strip_suffix(" UTC")?;
    NaiveDateTime::parse_from_str(text, "%a %Y-%m-%d %H:%M:%S%.f")
        .ok()
        .map(|n| n.and_utc())
}

fn num(props: &HashMap<String, String>, key: &str) -> Option<u64> {
    props
        .get(key)
        .and_then(|v| v.parse::<u64>().ok())
        .filter(|v| *v != u64::MAX)
}

fn truthy(v: &str) -> bool {
    matches!(v, "yes" | "true" | "1")
}

pub fn summary_from_props(props: &HashMap<String, String>) -> Option<UnitSummary> {
    let name = props.get("Id")?.clone();
    let get = |k: &str| props.get(k).cloned().unwrap_or_default();
    Some(UnitSummary {
        name,
        description: get("Description"),
        load_state: get("LoadState"),
        active_state: ActiveState::from_systemd(&get("ActiveState")),
        sub_state: get("SubState"),
        unit_file_state: props
            .get("UnitFileState")
            .filter(|s| !s.is_empty())
            .cloned(),
    })
}

pub fn status_from_props(scope: Scope, props: &HashMap<String, String>) -> Option<UnitStatus> {
    let summary = summary_from_props(props)?;
    let is_timer = summary.name.ends_with(".timer");
    let timer = is_timer.then(|| TimerInfo {
        next_elapse: props
            .get("NextElapseUSecRealtime")
            .and_then(|v| parse_timestamp(v)),
        last_trigger: props
            .get("LastTriggerUSec")
            .and_then(|v| parse_timestamp(v)),
        triggers_unit: props.get("Unit").filter(|s| !s.is_empty()).cloned(),
        persistent: props.get("Persistent").is_some_and(|v| truthy(v)),
    });
    let non_empty = |k: &str| props.get(k).filter(|s| !s.is_empty()).cloned();
    Some(UnitStatus {
        scope,
        main_pid: num(props, "MainPID")
            .filter(|p| *p > 0)
            .and_then(|p| u32::try_from(p).ok()),
        active_enter_timestamp: props
            .get("ActiveEnterTimestamp")
            .and_then(|v| parse_timestamp(v)),
        memory_current_bytes: num(props, "MemoryCurrent"),
        cpu_usage_nsec: num(props, "CPUUsageNSec"),
        tasks_current: num(props, "TasksCurrent"),
        restart_count: num(props, "NRestarts").and_then(|n| u32::try_from(n).ok()),
        result: non_empty("Result"),
        fragment_path: non_empty("FragmentPath"),
        source_path: non_empty("SourcePath"),
        timer,
        summary,
    })
}

#[derive(Deserialize)]
struct JsonUnit {
    unit: String,
    #[serde(default)]
    load: String,
    #[serde(default)]
    active: String,
    #[serde(default)]
    sub: String,
    #[serde(default)]
    description: String,
}

#[derive(Deserialize)]
struct JsonUnitFile {
    unit_file: String,
    #[serde(default)]
    state: String,
}

/// `systemctl list-units --output=json` (systemd >= 248).
pub fn parse_list_units_json(text: &str) -> Option<Vec<UnitSummary>> {
    let units: Vec<JsonUnit> = serde_json::from_str(text).ok()?;
    Some(
        units
            .into_iter()
            .map(|u| UnitSummary {
                name: u.unit,
                description: u.description,
                load_state: u.load,
                active_state: ActiveState::from_systemd(&u.active),
                sub_state: u.sub,
                unit_file_state: None,
            })
            .collect(),
    )
}

/// `systemctl list-unit-files --output=json`: Name zu Zustand.
pub fn parse_unit_files_json(text: &str) -> Option<HashMap<String, String>> {
    let files: Vec<JsonUnitFile> = serde_json::from_str(text).ok()?;
    Some(files.into_iter().map(|f| (f.unit_file, f.state)).collect())
}

/// Rückfall für ältere systemd-Versionen:
/// `systemctl list-units --all --plain --no-legend`.
pub fn parse_list_units_text(text: &str) -> Vec<UnitSummary> {
    text.lines()
        .filter_map(|line| {
            let line = line.trim_start_matches(|c: char| c == '●' || c == '*' || c.is_whitespace());
            let mut it = line.split_whitespace();
            let name = it.next()?;
            let load = it.next()?;
            let active = it.next()?;
            let sub = it.next()?;
            if !name.contains('.') {
                return None;
            }
            Some(UnitSummary {
                name: name.to_string(),
                description: it.collect::<Vec<_>>().join(" "),
                load_state: load.to_string(),
                active_state: ActiveState::from_systemd(active),
                sub_state: sub.to_string(),
                unit_file_state: None,
            })
        })
        .collect()
}

/// `list-unit-files --plain --no-legend`: "name state [preset]".
pub fn parse_unit_files_text(text: &str) -> HashMap<String, String> {
    text.lines()
        .filter_map(|l| {
            let mut it = l.split_whitespace();
            Some((it.next()?.to_string(), it.next()?.to_string()))
        })
        .collect()
}

fn kind_allowed(name: &str, kinds: &[UnitKind]) -> bool {
    let Some((_, suffix)) = name.rsplit_once('.') else {
        return false;
    };
    match UnitKind::from_suffix(suffix) {
        Some(k) => kinds.is_empty() || kinds.contains(&k),
        None => false,
    }
}

/// Vorlagen-Instanz `foo@bar.service` hat ihren Dateizustand an `foo@.service`.
fn file_state<'a>(files: &'a HashMap<String, String>, name: &str) -> Option<&'a String> {
    files.get(name).or_else(|| {
        let (stem, suffix) = name.rsplit_once('.')?;
        let (base, _) = stem.split_once('@')?;
        files.get(&format!("{base}@.{suffix}"))
    })
}

fn finish(
    mut units: Vec<UnitSummary>,
    files: &HashMap<String, String>,
    kinds: &[UnitKind],
) -> Vec<UnitSummary> {
    units.retain(|u| kind_allowed(&u.name, kinds));
    for u in &mut units {
        if u.unit_file_state.is_none() {
            u.unit_file_state = file_state(files, &u.name).cloned();
        }
    }
    units.sort_by(|a, b| a.name.cmp(&b.name));
    units.dedup_by(|a, b| a.name == b.name);
    units
}

// --- System-Scope über D-Bus -------------------------------------------------

async fn manager(conn: &zbus::Connection) -> Result<zbus::Proxy<'static>> {
    Ok(zbus::Proxy::new(conn, SYSTEMD, MANAGER_PATH, MANAGER_IFACE).await?)
}

async fn timed<T>(fut: impl std::future::Future<Output = zbus::Result<T>>) -> Result<T> {
    tokio::time::timeout(dbus::CALL_TIMEOUT, fut)
        .await
        .map_err(|_| Error::Timeout("D-Bus call timed out".into()))?
        .map_err(Error::from)
}

fn summary_from_tuple(t: UnitTuple) -> UnitSummary {
    UnitSummary {
        name: t.0,
        description: t.1,
        load_state: t.2,
        active_state: ActiveState::from_systemd(&t.3),
        sub_state: t.4,
        unit_file_state: None,
    }
}

async fn system_unit_files(m: &zbus::Proxy<'_>) -> HashMap<String, String> {
    // Der Dateizustand ist eine Zugabe: schlägt der Aufruf fehl, bleibt er leer.
    let rows: Vec<(String, String)> = timed(m.call("ListUnitFiles", &()))
        .await
        .unwrap_or_default();
    rows.into_iter()
        .filter_map(|(path, state)| {
            let base = path.rsplit('/').next()?.to_string();
            Some((base, state))
        })
        .collect()
}

async fn system_summaries(names: &[String], kinds: &[UnitKind]) -> Result<Vec<UnitSummary>> {
    let conn = dbus::system_bus().await?;
    let m = manager(&conn).await?;
    let rows: Vec<UnitTuple> = if names.is_empty() {
        timed(m.call("ListUnits", &())).await?
    } else {
        timed(m.call("ListUnitsByNames", &(names.to_vec(),))).await?
    };
    let mut units: Vec<UnitSummary> = rows.into_iter().map(summary_from_tuple).collect();
    if names.is_empty() {
        // ListUnits nennt auch Units, die nur als Abhängigkeit vorkommen und nicht existieren.
        units.retain(|u| u.load_state != "not-found");
    }
    let files = system_unit_files(&m).await;
    Ok(finish(units, &files, kinds))
}

async fn system_properties(unit: &str) -> Result<HashMap<String, String>> {
    let conn = dbus::system_bus().await?;
    let m = manager(&conn).await?;
    let path: OwnedObjectPath = match timed(m.call("GetUnit", &(unit,))).await {
        Ok(p) => p,
        // Nicht geladene Units lädt `LoadUnit` (ohne sie zu starten); so
        // erscheint auch eine unbekannte Unit mit `LoadState=not-found`.
        Err(Error::NotFound(_)) => timed(m.call("LoadUnit", &(unit,))).await?,
        Err(e) => return Err(e),
    };
    let mut props = dbus::get_all(
        &conn,
        SYSTEMD,
        path.as_str(),
        "org.freedesktop.systemd1.Unit",
    )
    .await?;
    let kind = unit.rsplit_once('.').map(|(_, s)| s).unwrap_or_default();
    let extra = match kind {
        "service" => Some("org.freedesktop.systemd1.Service"),
        "timer" => Some("org.freedesktop.systemd1.Timer"),
        _ => None,
    };
    if let Some(iface) = extra {
        // Fehlt die Schnittstelle, reichen die Unit-Eigenschaften.
        if let Ok(more) = dbus::get_all(&conn, SYSTEMD, path.as_str(), iface).await {
            props.extend(more);
        }
    }
    Ok(props)
}

// --- User-Scope über systemctl ------------------------------------------------

async fn user_summaries(
    cfg: &Config,
    user: &str,
    names: &[String],
    kinds: &[UnitKind],
) -> Result<Vec<UnitSummary>> {
    if !names.is_empty() {
        let out = user_systemctl(cfg, user)
            .arg("--timestamp=us+utc")
            .arg("show")
            .arg(format!("--property={SUMMARY_PROPERTIES}"))
            .arg("--")
            .args(names.iter().cloned())
            .run()
            .await?;
        if !out.success() {
            return Err(failed("systemctl show", &out));
        }
        let units = parse_show(&out.stdout_text())
            .iter()
            .filter_map(summary_from_props)
            .collect();
        return Ok(finish(units, &HashMap::new(), kinds));
    }

    let types = if kinds.is_empty() {
        UnitKind::ALL.iter().map(|k| k.suffix()).collect::<Vec<_>>()
    } else {
        kinds.iter().map(|k| k.suffix()).collect()
    }
    .join(",");
    let list = |json: bool| {
        let mut c = user_systemctl(cfg, user)
            .arg(format!("--type={types}"))
            .arg("--plain");
        if json {
            c = c.arg("--output=json");
        } else {
            c = c.arg("--no-legend");
        }
        c
    };
    let out = list(true).arg("list-units").arg("--all").run().await?;
    let units = match out
        .success()
        .then(|| parse_list_units_json(&out.stdout_text()))
    {
        Some(Some(u)) => u,
        // Ältere systemd-Versionen kennen `--output=json` für Listen nicht.
        _ => {
            let out = list(false).arg("list-units").arg("--all").run().await?;
            if !out.success() {
                return Err(failed("systemctl list-units", &out));
            }
            parse_list_units_text(&out.stdout_text())
        }
    };
    let files_out = list(true).arg("list-unit-files").run().await?;
    let files = files_out
        .success()
        .then(|| parse_unit_files_json(&files_out.stdout_text()))
        .flatten()
        .unwrap_or_default();
    let files = if files.is_empty() {
        match list(false).arg("list-unit-files").run().await {
            Ok(o) if o.success() => parse_unit_files_text(&o.stdout_text()),
            _ => files,
        }
    } else {
        files
    };
    Ok(finish(units, &files, kinds))
}

async fn user_properties(cfg: &Config, user: &str, unit: &str) -> Result<HashMap<String, String>> {
    let out = user_systemctl(cfg, user)
        .arg("--timestamp=us+utc")
        .arg("show")
        .arg(format!("--property={STATUS_PROPERTIES}"))
        .arg("--")
        .arg(unit)
        .run()
        .await?;
    if !out.success() {
        return Err(failed("systemctl show", &out));
    }
    parse_show(&out.stdout_text())
        .into_iter()
        .next()
        .ok_or_else(|| Error::not_found(format!("unit {unit} not found")))
}

// --- Öffentliche Operationen ---------------------------------------------------

pub async fn summaries_for(
    cfg: &Config,
    policy: &Policy,
    scope: &Scope,
    names: &[String],
    kinds: &[UnitKind],
) -> Result<Vec<UnitSummary>> {
    match scope {
        Scope::System => {
            require_systemd()?;
            system_summaries(names, kinds).await
        }
        Scope::User { user } => {
            let id = policy.resolve_user(user)?;
            user_summaries(cfg, &id.name, names, kinds).await
        }
    }
}

pub async fn list_units(
    cfg: &Config,
    policy: &Policy,
    p: &ListUnitsParams,
) -> Result<Vec<UnitSummary>> {
    let names: Vec<String> = p.names.iter().map(|n| n.to_string()).collect();
    summaries_for(cfg, policy, &p.scope, &names, &p.kinds).await
}

pub async fn unit_status(
    cfg: &Config,
    policy: &Policy,
    scope: Scope,
    unit: &UnitName,
) -> Result<UnitStatus> {
    let props = match &scope {
        Scope::System => {
            require_systemd()?;
            system_properties(unit.as_str()).await?
        }
        Scope::User { user } => {
            let id = policy.resolve_user(user)?;
            user_properties(cfg, &id.name, unit.as_str()).await?
        }
    };
    let status = status_from_props(scope, &props)
        .ok_or_else(|| Error::internal("systemd returned no unit name"))?;
    if status.summary.load_state == "not-found" {
        return Err(Error::not_found(format!("unit {unit} not found")));
    }
    Ok(status)
}

/// Aktueller Zustand einer Unit; `None`, wenn unbekannt oder nicht lesbar.
pub async fn active_state(
    cfg: &Config,
    policy: &Policy,
    scope: &Scope,
    unit: &str,
) -> Option<ActiveState> {
    let list = summaries_for(cfg, policy, scope, &[unit.to_string()], &[])
        .await
        .ok()?;
    list.into_iter()
        .find(|u| u.name == unit && u.load_state != "not-found")
        .map(|u| u.active_state)
}

pub async fn unit_action(
    cfg: &Config,
    policy: &Policy,
    scope: Scope,
    unit: UnitName,
    action: UnitAction,
) -> Result<UnitActionResult> {
    if !policy.unit_allowed(unit.as_str()) {
        return Err(Error::forbidden(format!(
            "unit {unit} is not on the unit allowlist of this agent"
        )));
    }
    if unit.is_template() {
        return Err(Error::invalid(
            "template units cannot be controlled directly",
        ));
    }
    let job = match &scope {
        Scope::System => {
            require_systemd()?;
            let conn = dbus::system_bus().await?;
            let m = manager(&conn).await?;
            let path: OwnedObjectPath =
                timed(m.call(action.dbus_method(), &(unit.as_str(), "replace"))).await?;
            path.to_string()
        }
        Scope::User { user } => {
            let id = policy.resolve_user(user)?;
            let verb = match action {
                UnitAction::Start => "start",
                UnitAction::Stop => "stop",
                UnitAction::Restart => "restart",
                UnitAction::Reload => "reload",
            };
            let out = user_systemctl(cfg, &id.name)
                .arg("--no-block")
                .arg(verb)
                .arg("--")
                .arg(unit.as_str())
                .run()
                .await?;
            if !out.success() {
                return Err(failed(&format!("systemctl {verb}"), &out));
            }
            // Im User-Scope gibt es keinen Job-Pfad: der Auftrag wurde nur eingereiht.
            String::new()
        }
    };
    Ok(UnitActionResult { unit, action, job })
}

/// Lädt eine System-Unit neu und wartet, bis der Auftrag beendet ist.
/// Intern für Caddy; die Allowlist für `UnitAction` gilt hier nicht, weil die
/// Unit aus der Agent-Konfiguration stammt, nicht aus der Anfrage.
pub async fn reload_system_unit_and_wait(unit: &str, wait: std::time::Duration) -> Result<()> {
    use futures::StreamExt;
    require_systemd()?;
    let conn = dbus::system_bus().await?;
    let m = manager(&conn).await?;
    // JobRemoved wird nur an Clients gesendet, die sich angemeldet haben.
    let _ = timed::<()>(m.call("Subscribe", &())).await;
    let mut signals = m.receive_signal("JobRemoved").await?;
    let job: OwnedObjectPath = timed(m.call("ReloadUnit", &(unit, "replace"))).await?;
    let waiting = async {
        while let Some(msg) = signals.next().await {
            let Ok((_id, path, _unit, result)) = msg
                .body()
                .deserialize::<(u32, OwnedObjectPath, String, String)>()
            else {
                continue;
            };
            if path == job {
                return Some(result);
            }
        }
        None
    };
    match tokio::time::timeout(wait, waiting).await {
        Ok(Some(result)) if result == "done" => Ok(()),
        Ok(Some(result)) => Err(Error::command_failed(
            format!("reloading {unit} finished with result `{result}`"),
            None,
        )),
        Ok(None) => Err(Error::internal("D-Bus signal stream ended unexpectedly")),
        Err(_) => Err(Error::Timeout(format!(
            "reloading {unit} did not finish in time"
        ))),
    }
}

pub async fn daemon_reload(cfg: &Config, policy: &Policy, scope: &Scope) -> Result<()> {
    match scope {
        Scope::System => {
            require_systemd()?;
            let conn = dbus::system_bus().await?;
            let m = manager(&conn).await?;
            timed::<()>(m.call("Reload", &())).await
        }
        Scope::User { user } => {
            let id = policy.resolve_user(user)?;
            let out = user_systemctl(cfg, &id.name)
                .arg("daemon-reload")
                .run()
                .await?;
            if out.success() {
                Ok(())
            } else {
                Err(failed("systemctl daemon-reload", &out))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHOW: &str = "Id=caddy.service
Description=Caddy web server
LoadState=loaded
ActiveState=active
SubState=running
UnitFileState=enabled
MainPID=812
ActiveEnterTimestamp=Fri 2026-11-27 10:15:30.123456 UTC
MemoryCurrent=48738304
CPUUsageNSec=1234567890
TasksCurrent=9
NRestarts=2
Result=success
FragmentPath=/usr/lib/systemd/system/caddy.service
SourcePath=

Id=missing.service
Description=missing.service
LoadState=not-found
ActiveState=inactive
SubState=dead
UnitFileState=
MemoryCurrent=[not set]
";

    #[test]
    fn show_blocks_and_status() {
        let blocks = parse_show(SHOW);
        assert_eq!(blocks.len(), 2);
        let st = status_from_props(Scope::System, &blocks[0]).unwrap();
        assert_eq!(st.summary.name, "caddy.service");
        assert_eq!(st.summary.active_state, ActiveState::Active);
        assert_eq!(st.summary.unit_file_state.as_deref(), Some("enabled"));
        assert_eq!(st.main_pid, Some(812));
        assert_eq!(st.memory_current_bytes, Some(48_738_304));
        assert_eq!(st.cpu_usage_nsec, Some(1_234_567_890));
        assert_eq!(st.restart_count, Some(2));
        assert_eq!(st.source_path, None);
        assert_eq!(
            st.active_enter_timestamp.unwrap().to_rfc3339(),
            "2026-11-27T10:15:30.123456+00:00"
        );
        assert!(st.timer.is_none());

        let missing = status_from_props(Scope::System, &blocks[1]).unwrap();
        assert_eq!(missing.summary.load_state, "not-found");
        assert_eq!(missing.memory_current_bytes, None);
    }

    #[test]
    fn timer_status() {
        let props = parse_show(
            "Id=backup.timer\nDescription=Backup\nLoadState=loaded\nActiveState=active\nSubState=waiting\nNextElapseUSecRealtime=1796000000000000\nLastTriggerUSec=0\nUnit=backup.service\nPersistent=yes\n",
        );
        let st = status_from_props(Scope::System, &props[0]).unwrap();
        let t = st.timer.unwrap();
        assert_eq!(t.triggers_unit.as_deref(), Some("backup.service"));
        assert!(t.persistent);
        assert!(t.next_elapse.is_some());
        assert!(t.last_trigger.is_none());
    }

    #[test]
    fn timestamps() {
        assert_eq!(
            parse_timestamp("Fri 2026-11-27 10:15:30 UTC")
                .unwrap()
                .timestamp(),
            1_795_774_530
        );
        assert_eq!(
            parse_timestamp("@1795774530").unwrap().timestamp(),
            1_795_774_530
        );
        assert_eq!(
            parse_timestamp("1795774530000000").unwrap().timestamp(),
            1_795_774_530
        );
        assert_eq!(parse_timestamp("0"), None);
        assert_eq!(parse_timestamp("18446744073709551615"), None);
        assert_eq!(parse_timestamp("n/a"), None);
        assert_eq!(parse_timestamp(""), None);
    }

    #[test]
    fn list_units_json_and_unit_files() {
        let json = r#"[
 {"unit":"caddy.service","load":"loaded","active":"active","sub":"running","description":"Caddy web server"},
 {"unit":"podman-web.service","load":"loaded","active":"failed","sub":"failed","description":"web"},
 {"unit":"backup@daily.service","load":"loaded","active":"inactive","sub":"dead","description":"Backup"},
 {"unit":"foo.scope","load":"loaded","active":"active","sub":"running","description":"scope"}
]"#;
        let units = parse_list_units_json(json).unwrap();
        let files = parse_unit_files_json(
            r#"[{"unit_file":"caddy.service","state":"enabled","preset":"enabled"},{"unit_file":"backup@.service","state":"static","preset":null}]"#,
        )
        .unwrap();
        let out = finish(units, &files, &[]);
        assert_eq!(out.len(), 3, "scope units are not supported");
        assert_eq!(out[0].name, "backup@daily.service");
        assert_eq!(out[0].unit_file_state.as_deref(), Some("static"));
        assert_eq!(out[1].unit_file_state.as_deref(), Some("enabled"));
        assert_eq!(out[2].active_state, ActiveState::Failed);
        let only_timers = finish(
            parse_list_units_json(json).unwrap(),
            &files,
            &[UnitKind::Timer],
        );
        assert!(only_timers.is_empty());
    }

    #[test]
    fn list_units_text_fallback() {
        let text = "  caddy.service     loaded    active   running Caddy web server
● podman-web.service loaded failed failed A web container
  user@1000.service loaded active running User Manager for UID 1000
not a unit line
";
        let units = parse_list_units_text(text);
        assert_eq!(units.len(), 3);
        assert_eq!(units[0].description, "Caddy web server");
        assert_eq!(units[1].name, "podman-web.service");
        assert_eq!(units[1].active_state, ActiveState::Failed);
        let files = parse_unit_files_text("caddy.service enabled enabled\nfoo.timer static -\n");
        assert_eq!(files["caddy.service"], "enabled");
        assert_eq!(files["foo.timer"], "static");
    }

    #[test]
    fn machine_argument_is_one_token() {
        assert_eq!(machine_arg("deploy"), "--machine=deploy@.host");
    }
}
