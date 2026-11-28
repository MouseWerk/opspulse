//! Angemeldete Sitzungen über `org.freedesktop.login1` (D-Bus).

use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::net::IpAddr;

use chrono::{DateTime, Datelike, Local, NaiveDateTime, TimeZone, Utc};
use opspulse_shared::model::host::DistroFamily;
use opspulse_shared::model::journal::MAX_JOURNAL_ENTRIES;
use opspulse_shared::model::security::{AuthLogSource, FailedLogin, FailedLoginKind, LoginSession};
use zbus::zvariant::OwnedObjectPath;

use crate::config::Config;
use crate::dbus;
use crate::error::{Error, Result};
use crate::exec::{Cmd, which};
use crate::fsio;
use crate::journal::{journal_time, parse_entry};
use crate::systemd;

const LOGIN1: &str = "org.freedesktop.login1";

pub fn session_from_props(
    id: String,
    user: String,
    uid: u32,
    props: &HashMap<String, String>,
) -> LoginSession {
    let non_empty = |k: &str| props.get(k).filter(|v| !v.is_empty()).cloned();
    LoginSession {
        id,
        user,
        uid,
        tty: non_empty("TTY"),
        remote_host: non_empty("RemoteHost"),
        service: props.get("Service").cloned().unwrap_or_default(),
        class: props.get("Class").cloned().unwrap_or_default(),
        state: props.get("State").cloned().unwrap_or_default(),
        started_at: props
            .get("Timestamp")
            .and_then(|v| systemd::parse_timestamp(v)),
    }
}

pub async fn active_sessions() -> Result<Vec<LoginSession>> {
    if !systemd::available() {
        return Err(Error::unsupported("this host does not run systemd-logind"));
    }
    let conn = dbus::system_bus().await?;
    let manager = zbus::Proxy::new(
        &conn,
        LOGIN1,
        "/org/freedesktop/login1",
        "org.freedesktop.login1.Manager",
    )
    .await?;
    let call = manager
        .call::<_, _, Vec<(String, u32, String, String, OwnedObjectPath)>>("ListSessions", &());
    let rows = tokio::time::timeout(dbus::CALL_TIMEOUT, call)
        .await
        .map_err(|_| Error::Timeout("ListSessions timed out".into()))??;
    let mut out = Vec::with_capacity(rows.len());
    for (id, uid, user, _seat, path) in rows {
        // Eine Sitzung kann zwischen Liste und Abfrage enden: überspringen.
        let Ok(props) = dbus::get_all(
            &conn,
            LOGIN1,
            path.as_str(),
            "org.freedesktop.login1.Session",
        )
        .await
        else {
            continue;
        };
        out.push(session_from_props(id, user, uid, &props));
    }
    out.sort_by(|a, b| a.started_at.cmp(&b.started_at).then(a.id.cmp(&b.id)));
    Ok(out)
}

// --- Fehlgeschlagene Anmeldungen ---------------------------------------------------

/// Gekürzte Rohzeile (höchstens 1 KiB, an einer Zeichengrenze).
fn short_raw(s: &str) -> String {
    let mut s = s.trim().to_string();
    if s.len() > 1024 {
        let mut cut = 1024;
        while !s.is_char_boundary(cut) {
            cut -= 1;
        }
        s.truncate(cut);
    }
    s
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SshdEvent {
    pub kind: FailedLoginKind,
    pub user: Option<String>,
    pub ip: Option<IpAddr>,
    pub port: Option<u16>,
}

fn find_ip(tokens: &[&str]) -> Option<IpAddr> {
    tokens.iter().find_map(|t| {
        t.trim_matches(|c| c == '[' || c == ']' || c == ':')
            .parse::<IpAddr>()
            .ok()
    })
}

fn find_port(tokens: &[&str]) -> Option<u16> {
    let i = tokens.iter().position(|t| *t == "port")?;
    tokens.get(i + 1)?.split(':').next()?.parse().ok()
}

/// Token direkt nach `user` („authenticating user root“, „invalid user x“).
fn user_after_keyword(tokens: &[&str]) -> Option<String> {
    let i = tokens.iter().position(|t| *t == "user")?;
    tokens.get(i + 1).map(|u| u.to_string())
}

/// Erkennt fehlgeschlagene Anmeldungen in sshd-Meldungen (auch `sshd-session`).
pub fn parse_sshd_message(msg: &str) -> Option<SshdEvent> {
    let msg = msg.trim();
    let msg = msg.strip_prefix("error: ").unwrap_or(msg);
    let tokens: Vec<&str> = msg.split_whitespace().collect();
    let mk = |kind, user: Option<String>| SshdEvent {
        kind,
        user: user.filter(|u| !u.is_empty()),
        ip: find_ip(&tokens),
        port: find_port(&tokens),
    };

    if let Some(rest) = msg.strip_prefix("Failed ") {
        let (method, rest) = rest.split_once(" for ")?;
        let (invalid, rest) = match rest
            .strip_prefix("invalid user ")
            .or_else(|| rest.strip_prefix("illegal user "))
        {
            Some(r) => (true, r),
            None => (false, rest),
        };
        let user = rest.split_once(" from ").map(|(u, _)| u.to_string());
        let kind = if invalid {
            FailedLoginKind::InvalidUser
        } else if method.starts_with("publickey") {
            FailedLoginKind::PublicKeyRejected
        } else {
            FailedLoginKind::WrongPassword
        };
        return Some(mk(kind, user));
    }
    if let Some(rest) = msg
        .strip_prefix("Invalid user ")
        .or_else(|| msg.strip_prefix("Illegal user "))
    {
        let user = rest.split_whitespace().next().map(str::to_string);
        return Some(mk(FailedLoginKind::InvalidUser, user));
    }
    if msg.starts_with("PAM: Authentication failure for ")
        || msg.starts_with("PAM: authentication error for ")
    {
        let user = tokens
            .get(4)
            .map(|u| u.to_string())
            .filter(|u| *u != "illegal");
        return Some(mk(FailedLoginKind::WrongPassword, user));
    }
    let preauth = msg.contains("[preauth]");
    if preauth
        && (msg.starts_with("Connection closed by")
            || msg.starts_with("Disconnected from")
            || msg.starts_with("Received disconnect from")
            || msg.starts_with("Connection reset by"))
    {
        return Some(mk(
            FailedLoginKind::PreauthDisconnect,
            user_after_keyword(&tokens),
        ));
    }
    if msg.starts_with("maximum authentication attempts exceeded for ")
        || msg.starts_with("Unable to negotiate with ")
        || msg.starts_with("Bad protocol version identification")
    {
        let user = msg
            .strip_prefix("maximum authentication attempts exceeded for ")
            .map(|r| r.trim_start_matches("invalid user "))
            .and_then(|r| r.split_whitespace().next())
            .map(str::to_string);
        return Some(mk(FailedLoginKind::Other, user));
    }
    None
}

/// Zerlegt eine Zeile aus `/var/log/secure` oder `/var/log/auth.log` in
/// Zeitstempel, Programm und Meldung. Unterstützt RFC 3339 und das klassische
/// Format ohne Jahr (lokale Zeit).
pub fn parse_auth_log_line(
    line: &str,
    now: DateTime<Utc>,
) -> Option<(DateTime<Utc>, String, String)> {
    let (ts, rest) = if line.starts_with(|c: char| c.is_ascii_digit()) {
        let (tok, rest) = line.split_once(' ')?;
        (
            DateTime::parse_from_rfc3339(tok).ok()?.with_timezone(&Utc),
            rest,
        )
    } else {
        let head = line.get(..15)?;
        let rest = line.get(16..)?;
        let local_now = now.with_timezone(&Local);
        let parse = |year: i32| {
            let naive =
                NaiveDateTime::parse_from_str(&format!("{year} {head}"), "%Y %b %e %H:%M:%S")
                    .ok()?;
            Local
                .from_local_datetime(&naive)
                .earliest()
                .map(|d| d.with_timezone(&Utc))
        };
        let mut ts = parse(local_now.year())?;
        // Das Protokoll kennt kein Jahr: liegt der Zeitpunkt in der Zukunft, war es das Vorjahr.
        if ts > now + chrono::Duration::days(1) {
            ts = parse(local_now.year() - 1)?;
        }
        (ts, rest)
    };
    let (_host, rest) = rest.split_once(' ')?;
    let (prog, msg) = rest.split_once(": ")?;
    let prog = prog.split('[').next()?.to_string();
    Some((ts, prog, msg.to_string()))
}

fn is_sshd(prog: &str) -> bool {
    matches!(prog, "sshd" | "sshd-session" | "sshd-auth")
}

fn login_from(ts: DateTime<Utc>, ev: SshdEvent, source: AuthLogSource, raw: &str) -> FailedLogin {
    FailedLogin {
        timestamp: ts,
        kind: ev.kind,
        user: ev.user,
        source_ip: ev.ip,
        source_port: ev.port,
        service: "sshd".into(),
        source,
        raw: short_raw(raw),
    }
}

const JOURNAL_SCAN_LINES: u32 = 20_000;
const LOG_TAIL_BYTES: u64 = 8 * 1024 * 1024;
const GREP: &str = "Failed|Invalid user|Illegal user|authenticating user|Connection closed by|Disconnected from|Received disconnect|Unable to negotiate|maximum authentication|Authentication failure|authentication error";

/// Liefert `Ok(None)`, wenn das Journal nicht nutzbar war.
async fn journal_logins(
    cfg: &Config,
    since: DateTime<Utc>,
) -> Result<Option<(Vec<FailedLogin>, usize)>> {
    let base = |grep: bool| {
        let mut a = vec![
            "--output=json".to_string(),
            "--no-pager".into(),
            "--quiet".into(),
            "--output-fields=MESSAGE,SYSLOG_IDENTIFIER,_COMM,_PID".into(),
            format!("--since={}", journal_time(since)),
            format!("-n{JOURNAL_SCAN_LINES}"),
        ];
        if grep {
            a.push(format!("--grep={GREP}"));
        }
        // OR-Verknüpfung: `+` trennt Gruppen, gleiche Felder verknüpft journalctl mit ODER.
        a.extend(
            [
                "SYSLOG_IDENTIFIER=sshd",
                "SYSLOG_IDENTIFIER=sshd-session",
                "+",
                "_COMM=sshd",
                "_COMM=sshd-session",
            ]
            .map(String::from),
        );
        a
    };
    let mut out = None;
    for grep in [true, false] {
        match Cmd::new("journalctl", cfg.limits.command_timeout())
            .args(base(grep))
            .max_output(48 * 1024 * 1024)
            .run()
            .await
        {
            Ok(o) if o.success() => {
                out = Some(o);
                break;
            }
            Ok(_) => continue,
            Err(crate::exec::ExecError::NotInstalled(_)) => return Ok(None),
            Err(e) => return Err(e.into()),
        }
    }
    let Some(out) = out else {
        return Ok(None);
    };
    let text = out.stdout_text();
    let mut seen = 0usize;
    let mut logins = Vec::new();
    for e in text.lines().filter_map(parse_entry) {
        seen += 1;
        if let Some(ev) = parse_sshd_message(&e.message) {
            logins.push(login_from(
                e.timestamp,
                ev,
                AuthLogSource::Journal,
                &e.message,
            ));
        }
    }
    Ok(Some((logins, seen)))
}

fn read_log_tail(path: &str) -> Result<Option<String>> {
    let p = std::path::Path::new(path);
    let Some((mut file, meta)) = fsio::open_regular(p)? else {
        return Ok(None);
    };
    if meta.len() > LOG_TAIL_BYTES {
        file.seek(SeekFrom::Start(meta.len() - LOG_TAIL_BYTES))?;
    }
    let mut buf = Vec::new();
    file.take(LOG_TAIL_BYTES).read_to_end(&mut buf)?;
    Ok(Some(String::from_utf8_lossy(&buf).into_owned()))
}

/// Wertet den Text einer Auth-Logdatei aus.
pub fn logins_from_log_text(
    text: &str,
    source: AuthLogSource,
    since: DateTime<Utc>,
    now: DateTime<Utc>,
) -> Vec<FailedLogin> {
    text.lines()
        .filter_map(|line| {
            let (ts, prog, msg) = parse_auth_log_line(line, now)?;
            if ts < since || !is_sshd(&prog) {
                return None;
            }
            Some(login_from(ts, parse_sshd_message(&msg)?, source, line))
        })
        .collect()
}

pub async fn failed_logins(
    cfg: &Config,
    family: DistroFamily,
    since: DateTime<Utc>,
    limit: u32,
) -> Result<Vec<FailedLogin>> {
    if limit == 0 || limit > MAX_JOURNAL_ENTRIES {
        return Err(Error::invalid(format!(
            "limit must be between 1 and {MAX_JOURNAL_ENTRIES}"
        )));
    }
    let mut logins = Vec::new();
    let mut journal_had_lines = false;
    match journal_logins(cfg, since).await? {
        Some((found, seen)) => {
            journal_had_lines = seen > 0;
            logins = found;
        }
        None => tracing::debug!("journal not usable for failed logins, falling back to log files"),
    }
    if !journal_had_lines {
        let candidates: &[(&str, AuthLogSource)] = match family {
            DistroFamily::RedHat => &[("/var/log/secure", AuthLogSource::VarLogSecure)],
            DistroFamily::Debian => &[("/var/log/auth.log", AuthLogSource::VarLogAuthLog)],
            DistroFamily::Other => &[
                ("/var/log/secure", AuthLogSource::VarLogSecure),
                ("/var/log/auth.log", AuthLogSource::VarLogAuthLog),
            ],
        };
        let mut file_found = false;
        for (path, source) in candidates {
            let text = tokio::task::spawn_blocking({
                let path = path.to_string();
                move || read_log_tail(&path)
            })
            .await
            .map_err(|e| Error::internal(format!("log read task failed: {e}")))??;
            if let Some(text) = text {
                file_found = true;
                logins.extend(logins_from_log_text(&text, *source, since, Utc::now()));
                break;
            }
        }
        if !file_found && which("journalctl").is_none() {
            return Err(Error::unsupported(
                "neither journalctl nor an auth log file is available on this host",
            ));
        }
    }
    logins.sort_by_key(|l| std::cmp::Reverse(l.timestamp));
    logins.truncate(limit as usize);
    Ok(logins)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_session() {
        let props: HashMap<String, String> = [
            ("TTY", "pts/0"),
            ("RemoteHost", "203.0.113.7"),
            ("Service", "sshd"),
            ("Class", "user"),
            ("State", "active"),
            ("Timestamp", "1795774530000000"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
        let s = session_from_props("12".into(), "deploy".into(), 1001, &props);
        assert_eq!(s.tty.as_deref(), Some("pts/0"));
        assert_eq!(s.remote_host.as_deref(), Some("203.0.113.7"));
        assert_eq!(s.service, "sshd");
        assert_eq!(s.started_at.unwrap().timestamp(), 1_795_774_530);

        let local = session_from_props("c1".into(), "gdm".into(), 120, &HashMap::new());
        assert_eq!(local.tty, None);
        assert_eq!(local.remote_host, None);
        assert_eq!(local.started_at, None);
    }

    fn ev(
        kind: FailedLoginKind,
        user: Option<&str>,
        ip: Option<&str>,
        port: Option<u16>,
    ) -> Option<SshdEvent> {
        Some(SshdEvent {
            kind,
            user: user.map(str::to_string),
            ip: ip.map(|i| i.parse().unwrap()),
            port,
        })
    }

    #[test]
    fn sshd_messages() {
        use FailedLoginKind::*;
        assert_eq!(
            parse_sshd_message(
                "Failed password for invalid user admin from 203.0.113.7 port 51234 ssh2"
            ),
            ev(InvalidUser, Some("admin"), Some("203.0.113.7"), Some(51234))
        );
        assert_eq!(
            parse_sshd_message("Failed password for root from 198.51.100.4 port 22 ssh2"),
            ev(WrongPassword, Some("root"), Some("198.51.100.4"), Some(22))
        );
        assert_eq!(
            parse_sshd_message(
                "Failed publickey for deploy from 192.0.2.10 port 40022 ssh2: RSA SHA256:abc"
            ),
            ev(
                PublicKeyRejected,
                Some("deploy"),
                Some("192.0.2.10"),
                Some(40022)
            )
        );
        assert_eq!(
            parse_sshd_message("Invalid user oracle from 2001:db8::5 port 4444"),
            ev(InvalidUser, Some("oracle"), Some("2001:db8::5"), Some(4444))
        );
        assert_eq!(
            parse_sshd_message(
                "Connection closed by authenticating user root 203.0.113.7 port 5555 [preauth]"
            ),
            ev(
                PreauthDisconnect,
                Some("root"),
                Some("203.0.113.7"),
                Some(5555)
            )
        );
        assert_eq!(
            parse_sshd_message(
                "Connection closed by invalid user test 203.0.113.7 port 5556 [preauth]"
            ),
            ev(
                PreauthDisconnect,
                Some("test"),
                Some("203.0.113.7"),
                Some(5556)
            )
        );
        assert_eq!(
            parse_sshd_message(
                "Disconnected from authenticating user root 203.0.113.7 port 5557 [preauth]"
            ),
            ev(
                PreauthDisconnect,
                Some("root"),
                Some("203.0.113.7"),
                Some(5557)
            )
        );
        assert_eq!(
            parse_sshd_message("Connection closed by 203.0.113.8 port 6000 [preauth]"),
            ev(PreauthDisconnect, None, Some("203.0.113.8"), Some(6000))
        );
        assert_eq!(
            parse_sshd_message(
                "Received disconnect from 203.0.113.9 port 6001:11: Bye Bye [preauth]"
            ),
            ev(PreauthDisconnect, None, Some("203.0.113.9"), Some(6001))
        );
        assert_eq!(
            parse_sshd_message(
                "error: maximum authentication attempts exceeded for invalid user admin from 203.0.113.7 port 5558 ssh2 [preauth]"
            ),
            ev(Other, Some("admin"), Some("203.0.113.7"), Some(5558))
        );
        assert_eq!(
            parse_sshd_message(
                "Unable to negotiate with 203.0.113.7 port 5559: no matching host key type found. Their offer: ssh-dss [preauth]"
            ),
            ev(Other, None, Some("203.0.113.7"), Some(5559))
        );
        assert_eq!(
            parse_sshd_message(
                "Accepted publickey for deploy from 192.0.2.10 port 40022 ssh2: ED25519 SHA256:x"
            ),
            None
        );
        assert_eq!(
            parse_sshd_message("Server listening on 0.0.0.0 port 22."),
            None
        );
        assert_eq!(
            parse_sshd_message("Disconnected from user deploy 192.0.2.10 port 40022"),
            None
        );
    }

    #[test]
    fn auth_log_lines() {
        let now = DateTime::parse_from_rfc3339("2026-11-28T12:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let (ts, prog, msg) = parse_auth_log_line(
            "2026-11-28T10:15:01.123456+01:00 web1 sshd-session[812]: Failed password for root from 203.0.113.7 port 22 ssh2",
            now,
        )
        .unwrap();
        assert_eq!(ts.to_rfc3339(), "2026-11-28T09:15:01.123456+00:00");
        assert_eq!(prog, "sshd-session");
        assert!(msg.starts_with("Failed password"));

        let (ts, prog, _) = parse_auth_log_line(
            "Nov  8 10:15:01 web1 sshd[812]: Invalid user x from 203.0.113.7 port 22",
            now,
        )
        .unwrap();
        let local = ts.with_timezone(&Local);
        assert_eq!(
            (local.month(), local.day(), chrono::Timelike::hour(&local)),
            (11, 8, 10)
        );
        assert_eq!(prog, "sshd");
        // Ein Dezember-Eintrag im November ist vom Vorjahr.
        let (ts, _, _) = parse_auth_log_line("Dec 30 23:00:00 h sshd[1]: x", now).unwrap();
        assert_eq!(ts.with_timezone(&Local).year(), 2025);
        assert!(parse_auth_log_line("garbage", now).is_none());
    }

    #[test]
    fn auth_log_text_filters_by_time_and_program() {
        let now = DateTime::parse_from_rfc3339("2026-11-28T12:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let since = DateTime::parse_from_rfc3339("2026-11-28T09:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let text = "2026-11-28T08:00:00+00:00 h sshd[1]: Failed password for root from 203.0.113.1 port 22 ssh2
2026-11-28T10:00:00+00:00 h sshd[2]: Failed password for root from 203.0.113.2 port 22 ssh2
2026-11-28T10:01:00+00:00 h sudo[3]: Failed password for root from 203.0.113.3 port 22 ssh2
2026-11-28T10:02:00+00:00 h sshd[4]: Accepted password for root from 203.0.113.4 port 22 ssh2
";
        let l = logins_from_log_text(text, AuthLogSource::VarLogAuthLog, since, now);
        assert_eq!(l.len(), 1);
        assert_eq!(l[0].source_ip, Some("203.0.113.2".parse().unwrap()));
        assert_eq!(l[0].source, AuthLogSource::VarLogAuthLog);
        assert_eq!(l[0].service, "sshd");
    }

    #[test]
    fn raw_line_is_capped() {
        assert_eq!(short_raw(&"ä".repeat(2000)).len(), 1024);
        assert_eq!(short_raw("  x \n"), "x \n".trim());
    }

    #[tokio::test]
    async fn limit_is_validated() {
        let cfg = Config::default();
        assert!(matches!(
            failed_logins(&cfg, DistroFamily::Debian, Utc::now(), 0).await,
            Err(Error::InvalidRequest(_))
        ));
        assert!(matches!(
            failed_logins(
                &cfg,
                DistroFamily::Debian,
                Utc::now(),
                MAX_JOURNAL_ENTRIES + 1
            )
            .await,
            Err(Error::InvalidRequest(_))
        ));
    }
}
