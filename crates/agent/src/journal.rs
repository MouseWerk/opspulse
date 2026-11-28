//! Journal: Abfragen und Streams über `journalctl --output=json`.

use std::time::Duration;

use chrono::{DateTime, Utc};
use opspulse_shared::model::journal::{JournalEntry, JournalPage, JournalQuery, SyslogPriority};
use opspulse_shared::names::{JournalCursor, Scope};
use opspulse_shared::protocol::StreamItem;
use serde_json::Value;
use tokio::io::BufReader;
use tokio::sync::mpsc;

use crate::config::{Config, Policy};
use crate::error::{Error, Result};
use crate::exec::{Cmd, LineRead, read_line_capped};

/// Obergrenze für eine einzelne Journalzeile im Stream (1 MiB).
const MAX_LINE: usize = 1024 * 1024;
/// Obergrenze der Rohdaten einer Abfrage (32 MiB).
const MAX_QUERY_OUTPUT: usize = 32 * 1024 * 1024;
/// So viele Rohzeilen liest eine Abfrage mit `contains`-Filter höchstens.
const MAX_SCAN_LINES: u32 = 20_000;

/// Zeitangabe im Format, das `journalctl --since=` sicher versteht.
pub fn journal_time(t: DateTime<Utc>) -> String {
    t.format("%Y-%m-%d %H:%M:%S UTC").to_string()
}

/// Baut die festen Argumente für `journalctl`. `follow` hängt `-f` an.
pub fn build_args(
    q: &JournalQuery,
    uid: Option<u32>,
    line_limit: u32,
    follow: bool,
) -> Vec<String> {
    let mut a = vec![
        "--output=json".to_string(),
        "--no-pager".into(),
        "--quiet".into(),
    ];
    if let Some(p) = q.max_priority {
        a.push(format!("--priority={}", p.level()));
    }
    if let Some(t) = q.since {
        a.push(format!("--since={}", journal_time(t)));
    }
    if let Some(t) = q.until {
        a.push(format!("--until={}", journal_time(t)));
    }
    if let Some(c) = &q.after_cursor {
        a.push(format!("--after-cursor={c}"));
    }
    // Vorwärts blättern (Abfrage ab einem Cursor): `-n` würde die *letzten* N
    // Einträge nach dem Cursor liefern und dazwischen eine Lücke lassen. Ohne
    // `-n` kommen sie ab dem Cursor in Reihenfolge; `query` behält die ersten.
    if follow || q.after_cursor.is_none() {
        a.push(format!("-n{line_limit}"));
    }
    if follow {
        a.push("--follow".into());
    }
    let user_scope = uid.is_some();
    for u in &q.units {
        a.push(if user_scope {
            format!("--user-unit={u}")
        } else {
            format!("--unit={u}")
        });
    }
    if let Some(uid) = uid {
        // Übereinstimmung auf das Feld, nicht als Option: bewusst nach den Flags.
        a.push(format!("_UID={uid}"));
    }
    a
}

fn field<'a>(v: &'a Value, key: &str) -> Option<&'a Value> {
    match v.get(key)? {
        // Doppelt vorhandene Felder liefert journalctl als Array: das erste gilt.
        Value::Array(items) if items.iter().all(Value::is_string) => items.first(),
        other => Some(other),
    }
}

fn field_str(v: &Value, key: &str) -> Option<String> {
    field(v, key)?.as_str().map(str::to_string)
}

/// `MESSAGE` ist ein String, bei Binärdaten ein Array von Bytes, `null` kommt vor.
fn message_text(v: &Value) -> String {
    match v.get("MESSAGE") {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(bytes)) => {
            let raw: Vec<u8> = bytes
                .iter()
                .filter_map(|b| b.as_u64().and_then(|n| u8::try_from(n).ok()))
                .collect();
            String::from_utf8_lossy(&raw).into_owned()
        }
        _ => String::new(),
    }
}

/// Parst eine JSON-Zeile von `journalctl -o json`.
pub fn parse_entry(line: &str) -> Option<JournalEntry> {
    let v: Value = serde_json::from_str(line).ok()?;
    let cursor = JournalCursor::parse(field_str(&v, "__CURSOR")?).ok()?;
    let us: i64 = field_str(&v, "__REALTIME_TIMESTAMP")?.parse().ok()?;
    let timestamp = DateTime::from_timestamp_micros(us)?;
    let priority = field_str(&v, "PRIORITY")
        .and_then(|p| p.parse::<u8>().ok())
        .and_then(SyslogPriority::from_level);
    let unit = field_str(&v, "_SYSTEMD_UNIT")
        .or_else(|| field_str(&v, "_SYSTEMD_USER_UNIT"))
        .or_else(|| field_str(&v, "UNIT"))
        .or_else(|| field_str(&v, "USER_UNIT"));
    Some(JournalEntry {
        cursor,
        timestamp,
        priority,
        unit,
        identifier: field_str(&v, "SYSLOG_IDENTIFIER"),
        pid: field_str(&v, "_PID").and_then(|p| p.parse().ok()),
        message: message_text(&v),
    })
}

/// Groß-/Kleinschreibung ignorierende Teilzeichenkette in Meldung, Unit und Identifier.
pub fn matches_contains(e: &JournalEntry, needle_lower: &str) -> bool {
    e.message.to_lowercase().contains(needle_lower)
        || e.identifier
            .as_deref()
            .is_some_and(|i| i.to_lowercase().contains(needle_lower))
        || e.unit
            .as_deref()
            .is_some_and(|u| u.to_lowercase().contains(needle_lower))
}

fn resolve_uid(policy: &Policy, scope: &Scope) -> Result<Option<u32>> {
    match scope {
        Scope::System => Ok(None),
        Scope::User { user } => Ok(Some(policy.resolve_user(user)?.uid)),
    }
}

fn check(q: &JournalQuery) -> Result<()> {
    q.check_limits().map_err(Error::InvalidRequest)
}

pub async fn query(cfg: &Config, policy: &Policy, q: &JournalQuery) -> Result<JournalPage> {
    check(q)?;
    let uid = resolve_uid(policy, &q.scope)?;
    let needle = q.contains.as_ref().map(|c| c.to_lowercase());
    let max = q.max_entries as usize;
    // Ohne Textfilter genügt ein Eintrag mehr, um `truncated` zu erkennen.
    let raw_limit = if needle.is_some() {
        MAX_SCAN_LINES
    } else {
        q.max_entries + 1
    };
    let out = Cmd::new("journalctl", cfg.limits.command_timeout())
        .args(build_args(q, uid, raw_limit, false))
        .max_output(MAX_QUERY_OUTPUT)
        .run()
        .await?;
    if !out.success() {
        return Err(Error::command_failed(
            format!("journalctl failed: {}", out.stderr_text().trim()),
            Some(serde_json::json!({ "exit_code": out.status })),
        ));
    }
    let text = out.stdout_text();
    let mut entries: Vec<JournalEntry> = text
        .lines()
        .filter_map(parse_entry)
        .filter(|e| needle.as_deref().is_none_or(|n| matches_contains(e, n)))
        .collect();
    let scan_capped = needle.is_some() && text.lines().count() >= MAX_SCAN_LINES as usize;
    let mut truncated = out.truncated || scan_capped;
    if entries.len() > max {
        if q.after_cursor.is_some() {
            // Ab einem Cursor: die ältesten, damit die nächste Seite lückenlos anschließt.
            entries.truncate(max);
        } else {
            // Sonst die neuesten.
            entries.drain(..entries.len() - max);
        }
        truncated = true;
    }
    let last_cursor = entries.last().map(|e| e.cursor.clone());
    Ok(JournalPage {
        entries,
        last_cursor,
        truncated,
    })
}

/// Liefert Einträge als Stream in `tx`, bis der Empfänger weg ist oder
/// `journalctl` endet. Bei vollem Kanal werden Einträge verworfen und als
/// `Lagged` gemeldet. Das Kind wird beim Verlassen der Funktion beendet.
pub async fn follow(policy: &Policy, q: &JournalQuery, tx: mpsc::Sender<StreamItem>) -> Result<()> {
    check(q)?;
    if q.until.is_some() {
        return Err(Error::invalid("until is not supported for follow streams"));
    }
    let uid = resolve_uid(policy, &q.scope)?;
    let needle = q.contains.as_ref().map(|c| c.to_lowercase());
    let mut child = Cmd::new("journalctl", Duration::from_secs(1))
        .args(build_args(q, uid, q.max_entries, true))
        .spawn_stream()?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| Error::internal("journalctl has no stdout"))?;
    let mut reader = BufReader::new(stdout);
    let mut buf = Vec::new();
    let mut skipped: u64 = 0;
    loop {
        match read_line_capped(&mut reader, &mut buf, MAX_LINE).await? {
            LineRead::Eof => break,
            LineRead::TooLong => continue,
            LineRead::Line => {}
        }
        let Some(entry) = std::str::from_utf8(&buf).ok().and_then(parse_entry) else {
            continue;
        };
        if needle
            .as_deref()
            .is_some_and(|n| !matches_contains(&entry, n))
        {
            continue;
        }
        if skipped > 0 {
            match tx.try_send(StreamItem::Lagged { skipped }) {
                Ok(()) => skipped = 0,
                Err(mpsc::error::TrySendError::Full(_)) => {
                    skipped += 1;
                    continue;
                }
                Err(mpsc::error::TrySendError::Closed(_)) => return Ok(()),
            }
        }
        match tx.try_send(StreamItem::JournalEntry(entry)) {
            Ok(()) => {}
            Err(mpsc::error::TrySendError::Full(_)) => skipped += 1,
            Err(mpsc::error::TrySendError::Closed(_)) => return Ok(()),
        }
    }
    let status = child.wait().await.ok().and_then(|s| s.code());
    Err(Error::command_failed(
        format!("journalctl ended unexpectedly (exit status {status:?})"),
        None,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use opspulse_shared::names::{LinuxUserName, UnitName};

    const LINE: &str = r#"{"_SELINUX_CONTEXT":"kernel","__REALTIME_TIMESTAMP":"1764324123456789","__MONOTONIC_TIMESTAMP":"123456789","_BOOT_ID":"abc","_TRANSPORT":"stdout","PRIORITY":"6","SYSLOG_FACILITY":"3","_UID":"0","_GID":"0","_SYSTEMD_UNIT":"caddy.service","SYSLOG_IDENTIFIER":"caddy","_PID":"812","MESSAGE":"{\"level\":\"info\",\"msg\":\"served\"}","__CURSOR":"s=abc;i=1f4;b=def;m=75bcd15;t=64a1;x=9f","_HOSTNAME":"web1"}"#;

    fn query() -> JournalQuery {
        JournalQuery {
            scope: Scope::System,
            units: vec![],
            since: None,
            until: None,
            after_cursor: None,
            max_priority: None,
            contains: None,
            max_entries: 100,
        }
    }

    #[test]
    fn parses_a_real_entry() {
        let e = parse_entry(LINE).unwrap();
        assert_eq!(e.cursor.as_str(), "s=abc;i=1f4;b=def;m=75bcd15;t=64a1;x=9f");
        assert_eq!(e.timestamp.timestamp(), 1_764_324_123);
        assert_eq!(e.priority, Some(SyslogPriority::Info));
        assert_eq!(e.unit.as_deref(), Some("caddy.service"));
        assert_eq!(e.identifier.as_deref(), Some("caddy"));
        assert_eq!(e.pid, Some(812));
        assert!(e.message.contains("served"));
    }

    #[test]
    fn binary_message_is_decoded_lossily() {
        let line = r#"{"__CURSOR":"c1","__REALTIME_TIMESTAMP":"1000000","MESSAGE":[104,105,255,33],"PRIORITY":"3","_SYSTEMD_USER_UNIT":"web.service"}"#;
        let e = parse_entry(line).unwrap();
        assert_eq!(e.message, "hi\u{fffd}!");
        assert_eq!(e.priority, Some(SyslogPriority::Err));
        assert_eq!(e.unit.as_deref(), Some("web.service"));
    }

    #[test]
    fn duplicate_fields_and_missing_message() {
        let line = r#"{"__CURSOR":"c1","__REALTIME_TIMESTAMP":"1000000","SYSLOG_IDENTIFIER":["a","b"],"MESSAGE":null}"#;
        let e = parse_entry(line).unwrap();
        assert_eq!(e.identifier.as_deref(), Some("a"));
        assert_eq!(e.message, "");
        assert!(parse_entry("{}").is_none());
        assert!(parse_entry("not json").is_none());
    }

    #[test]
    fn contains_is_case_insensitive() {
        let e = parse_entry(LINE).unwrap();
        assert!(matches_contains(&e, "served"));
        assert!(matches_contains(&e, "caddy"));
        assert!(!matches_contains(&e, "nginx"));
        assert!(matches_contains(&e, &"SERVED".to_lowercase()));
    }

    #[test]
    fn system_args() {
        let mut q = query();
        q.units = vec![UnitName::parse("caddy.service").unwrap()];
        q.max_priority = Some(SyslogPriority::Warning);
        q.since = DateTime::from_timestamp(1_764_324_123, 0);
        q.after_cursor = Some(JournalCursor::parse("s=abc;i=1").unwrap());
        let a = build_args(&q, None, 101, false);
        assert_eq!(
            a,
            vec![
                "--output=json",
                "--no-pager",
                "--quiet",
                "--priority=4",
                "--since=2025-11-28 10:02:03 UTC",
                "--after-cursor=s=abc;i=1",
                "--unit=caddy.service",
            ]
        );
        // Stream ab Cursor: weiter mit -n und --follow.
        let f = build_args(&q, None, 5, true);
        assert!(f.contains(&"--follow".to_string()) && f.contains(&"-n5".to_string()));
        // Ohne Cursor: die letzten N.
        q.after_cursor = None;
        assert!(build_args(&q, None, 101, false).contains(&"-n101".to_string()));
    }

    #[test]
    fn user_args_use_user_unit_and_uid() {
        let mut q = query();
        q.scope = Scope::User {
            user: LinuxUserName::parse("deploy").unwrap(),
        };
        q.units = vec![UnitName::parse("web.service").unwrap()];
        let a = build_args(&q, Some(1001), 10, false);
        assert!(a.contains(&"--user-unit=web.service".to_string()));
        assert_eq!(a.last().unwrap(), "_UID=1001");
        assert!(!a.iter().any(|x| x.starts_with("--unit=")));
    }

    #[test]
    fn limits_are_checked() {
        let mut q = query();
        q.max_entries = 0;
        assert!(matches!(check(&q), Err(Error::InvalidRequest(_))));
        q.max_entries = 10;
        q.contains = Some(String::new());
        assert!(matches!(check(&q), Err(Error::InvalidRequest(_))));
    }

    #[tokio::test]
    async fn follow_rejects_until() {
        let cfg = Config::default();
        let policy = Policy::new(&cfg).unwrap();
        let mut q = query();
        q.until = Some(Utc::now());
        let (tx, _rx) = mpsc::channel(1);
        assert!(matches!(
            follow(&policy, &q, tx).await,
            Err(Error::InvalidRequest(_))
        ));
    }
}
