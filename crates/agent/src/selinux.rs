//! SELinux-Status, AVC-Denials und `restorecon` nach Schreibzugriffen.

use std::path::Path;

use chrono::{Duration, Utc};
use opspulse_shared::model::security::{SelinuxMode, SelinuxStatus};

use crate::config::Config;
use crate::error::Result;
use crate::exec::{Cmd, which};
use crate::journal::journal_time;

const ENFORCE: &str = "/sys/fs/selinux/enforce";
const CONFIG: &str = "/etc/selinux/config";

/// Ist SELinux im Kernel aktiv (selinuxfs eingehängt)?
pub fn active() -> bool {
    Path::new(ENFORCE).exists()
}

pub fn parse_enforce(text: &str) -> SelinuxMode {
    match text.trim() {
        "1" => SelinuxMode::Enforcing,
        _ => SelinuxMode::Permissive,
    }
}

fn parse_mode(v: &str) -> Option<SelinuxMode> {
    match v.trim().to_ascii_lowercase().as_str() {
        "enforcing" => Some(SelinuxMode::Enforcing),
        "permissive" => Some(SelinuxMode::Permissive),
        "disabled" => Some(SelinuxMode::Disabled),
        _ => None,
    }
}

/// `SELINUX=` und `SELINUXTYPE=` aus `/etc/selinux/config`.
pub fn parse_config(text: &str) -> (Option<SelinuxMode>, Option<String>) {
    let mut mode = None;
    let mut policy = None;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('#') {
            continue;
        }
        if let Some(v) = line.strip_prefix("SELINUXTYPE=") {
            policy = Some(v.trim().to_string()).filter(|s| !s.is_empty());
        } else if let Some(v) = line.strip_prefix("SELINUX=") {
            mode = parse_mode(v);
        }
    }
    (mode, policy)
}

/// Zählt AVC-Denials in Journalzeilen (`journalctl -o cat _TRANSPORT=audit`).
pub fn count_denials(text: &str) -> u32 {
    let n = text
        .lines()
        .filter(|l| {
            let l = l.to_ascii_lowercase();
            l.contains("avc") && l.contains("denied")
        })
        .count();
    u32::try_from(n).unwrap_or(u32::MAX)
}

pub async fn status(cfg: &Config) -> Result<SelinuxStatus> {
    let supported = active();
    let current_mode = if supported {
        std::fs::read_to_string(ENFORCE)
            .map(|t| parse_enforce(&t))
            .unwrap_or(SelinuxMode::Permissive)
    } else {
        SelinuxMode::Disabled
    };
    let (config_mode, policy) = std::fs::read_to_string(CONFIG)
        .map(|t| parse_config(&t))
        .unwrap_or((None, None));

    let container_selinux = if which("rpm").is_some() {
        match Cmd::new("rpm", cfg.limits.command_timeout())
            .args(["-q", "container-selinux"])
            .run()
            .await
        {
            Ok(o) => match o.status {
                Some(0) => Some(true),
                Some(1) => Some(false),
                _ => None,
            },
            Err(_) => None,
        }
    } else {
        None
    };

    let recent_denials = if supported {
        let since = journal_time(Utc::now() - Duration::hours(24));
        match Cmd::new("journalctl", cfg.limits.command_timeout())
            .args([
                "--output=cat".to_string(),
                "--no-pager".into(),
                "--quiet".into(),
                format!("--since={since}"),
                "_TRANSPORT=audit".into(),
            ])
            .max_output(16 * 1024 * 1024)
            .run()
            .await
        {
            Ok(o) if o.success() => Some(count_denials(&o.stdout_text())),
            _ => None,
        }
    } else {
        None
    };

    Ok(SelinuxStatus {
        supported,
        current_mode,
        config_mode,
        policy,
        container_selinux,
        recent_denials,
    })
}

/// Setzt nach einem Schreibzugriff den SELinux-Kontext zurück. Ohne SELinux
/// oder ohne `restorecon` passiert nichts; Fehler werden nur geloggt, weil die
/// Datei dann bereits korrekt geschrieben ist.
pub async fn restorecon(cfg: &Config, path: &Path) {
    if !active() || which("restorecon").is_none() {
        return;
    }
    let run = Cmd::new("restorecon", cfg.limits.command_timeout())
        .arg("-F")
        .arg(path)
        .run()
        .await;
    match run {
        Ok(o) if o.success() => {}
        Ok(o) => {
            tracing::warn!(path = %path.display(), stderr = %o.stderr_text().trim(), "restorecon failed")
        }
        Err(e) => tracing::warn!(path = %path.display(), error = %e, "restorecon failed"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enforce_file() {
        assert_eq!(parse_enforce("1"), SelinuxMode::Enforcing);
        assert_eq!(parse_enforce("0\n"), SelinuxMode::Permissive);
    }

    #[test]
    fn config_file() {
        let text = "\n# This file controls the state of SELinux on the system.\n# SELINUX= can take one of these three values:\n#     enforcing - SELinux security policy is enforced.\nSELINUX=enforcing\n# SELINUXTYPE= can take one of these three values:\nSELINUXTYPE=targeted\n";
        assert_eq!(
            parse_config(text),
            (Some(SelinuxMode::Enforcing), Some("targeted".into()))
        );
        assert_eq!(
            parse_config("SELINUX=disabled\n").0,
            Some(SelinuxMode::Disabled)
        );
        assert_eq!(parse_config("").0, None);
    }

    #[test]
    fn counts_avc_denials() {
        let text = "AVC avc:  denied  { read } for  pid=1234 comm=\"nginx\" name=\"x\" dev=\"dm-0\" ino=1 scontext=system_u:system_r:httpd_t:s0 tcontext=system_u:object_r:user_home_t:s0 tclass=file permissive=0
USER_ACCT pid=99 uid=0 auid=1000 ses=3 msg='op=PAM:accounting grantors=pam_unix acct=\"root\" exe=\"/usr/bin/sudo\" res=success'
type=1400 audit(1764324123.456:789): avc:  denied  { write } for pid=1 comm=\"x\"
SERVICE_START pid=1 uid=0 msg='unit=sshd comm=\"systemd\" res=success'
";
        assert_eq!(count_denials(text), 2);
        assert_eq!(count_denials(""), 0);
    }
}
