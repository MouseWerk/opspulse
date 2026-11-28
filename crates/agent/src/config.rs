//! Konfiguration (`/etc/opspulse/agent.toml`) und die daraus abgeleitete
//! Richtlinie (Glob-Allowlists, erlaubte Benutzer).

use std::collections::HashSet;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::time::Duration;

use globset::{Glob, GlobBuilder, GlobSet, GlobSetBuilder};
use nix::unistd::User;
use opspulse_shared::model::caddy::ReloadMethod;
use opspulse_shared::names::{LinuxUserName, UnitName};
use serde::Deserialize;

use crate::error::{Error, Result};
use crate::fsio::Identity;

pub const DEFAULT_CONFIG_PATH: &str = "/etc/opspulse/agent.toml";

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("cannot read {path}: {source}")]
    Read {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("cannot parse {path}: {source}")]
    Parse {
        path: PathBuf,
        source: toml::de::Error,
    },
    #[error("invalid configuration: {0}")]
    Invalid(String),
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Config {
    /// Pfad des Unix-Sockets.
    pub socket_path: PathBuf,
    /// Gruppe des Sockets (Modus 0660, Eigentümer root). Leer: Gruppe root.
    pub socket_group: String,
    /// Erlaubte Peer-UIDs. UID 0 ist immer erlaubt; leer heißt: nur root.
    pub allowed_peer_uids: Vec<u32>,
    /// Ohne `true` beantwortet der Agent jede verändernde Anfrage mit `Forbidden`.
    pub allow_mutations: bool,
    /// Glob-Muster für Units, die `UnitAction` steuern darf.
    pub unit_allowlist: Vec<String>,
    /// Benutzer, deren rootless Quadlets und User-Units der Agent anfasst.
    pub quadlet_users: Vec<String>,
    /// Glob-Muster für `HashFiles` und `ReadFile` (`*` überschreitet kein `/`, `**` schon).
    pub drift_paths: Vec<String>,
    pub caddy: CaddyConfig,
    pub limits: Limits,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct CaddyConfig {
    /// Name oder absoluter Pfad des Caddy-Programms.
    pub binary: String,
    pub caddyfile_path: PathBuf,
    /// `http://localhost:2019`, `http://127.0.0.1:2019`, `http://[::1]:2019` oder `unix//pfad`.
    pub admin_api: String,
    pub reload_method: ReloadMethod,
    pub service_unit: String,
    /// Speicherverzeichnis von Caddy. Ohne Angabe wird es automatisch gesucht.
    pub storage_dir: Option<PathBuf>,
    /// Name des Caddy-Containers. Gesetzt: `caddy`-Befehle laufen per `<runtime> exec`.
    pub container: Option<String>,
    /// `docker`, `podman` oder ein absoluter Pfad. Pflicht, wenn `container` gesetzt ist.
    pub container_runtime: Option<String>,
    /// Pfad der Caddyfile im Container.
    pub container_caddyfile_path: PathBuf,
    /// Wie der Agent die Caddyfile auf dem Host schreibt.
    pub write_mode: WriteMode,
}

/// Schreibweise der Caddyfile auf dem Host.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WriteMode {
    /// Tempdatei und `rename` (atomar, neuer Inode).
    Rename,
    /// Bestehende Datei kürzen und überschreiben (Inode bleibt, nötig für Datei-Bind-Mounts).
    InPlace,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Limits {
    pub max_connections: u32,
    pub max_streams: u32,
    /// Timeout für einzelne Programme (journalctl, firewall-cmd, ...).
    pub command_timeout_secs: u64,
    /// Timeout für lange Programme (`apt-get update`, `dnf makecache`).
    pub long_command_timeout_secs: u64,
    /// Gesamtdauer einer Anfrage ohne Paketaktualisierung.
    pub request_timeout_secs: u64,
    /// Eine Verbindung ohne Anfrage wird nach so vielen Sekunden geschlossen.
    pub idle_timeout_secs: u64,
    /// Größte Datei, die `HashFiles`/`ReadFile` hashen.
    pub max_hash_file_bytes: u64,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            socket_path: PathBuf::from(opspulse_shared::DEFAULT_AGENT_SOCKET),
            socket_group: "opspulse".into(),
            allowed_peer_uids: Vec::new(),
            allow_mutations: false,
            unit_allowlist: Vec::new(),
            quadlet_users: Vec::new(),
            drift_paths: Vec::new(),
            caddy: CaddyConfig::default(),
            limits: Limits::default(),
        }
    }
}

impl Default for CaddyConfig {
    fn default() -> Self {
        Self {
            binary: "caddy".into(),
            caddyfile_path: PathBuf::from("/etc/caddy/Caddyfile"),
            admin_api: "http://localhost:2019".into(),
            reload_method: ReloadMethod::AdminApi,
            service_unit: "caddy.service".into(),
            storage_dir: None,
            container: None,
            container_runtime: None,
            container_caddyfile_path: PathBuf::from("/etc/caddy/Caddyfile"),
            write_mode: WriteMode::Rename,
        }
    }
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_connections: 16,
            max_streams: 4,
            command_timeout_secs: 30,
            long_command_timeout_secs: 900,
            request_timeout_secs: 120,
            idle_timeout_secs: 300,
            max_hash_file_bytes: 64 * 1024 * 1024,
        }
    }
}

impl Limits {
    pub fn command_timeout(&self) -> Duration {
        Duration::from_secs(self.command_timeout_secs)
    }

    pub fn long_command_timeout(&self) -> Duration {
        Duration::from_secs(self.long_command_timeout_secs)
    }

    pub fn request_timeout(&self) -> Duration {
        Duration::from_secs(self.request_timeout_secs)
    }

    pub fn idle_timeout(&self) -> Duration {
        Duration::from_secs(self.idle_timeout_secs)
    }
}

/// Ziel der Caddy-Admin-API. Nur Loopback und Unix-Sockets sind zulässig.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AdminAddr {
    Tcp {
        /// Wert für `Host:` und `caddy reload --address`, z. B. `localhost:2019`.
        host_port: String,
        /// Adresse zum Verbinden.
        connect: String,
    },
    Unix(PathBuf),
}

impl AdminAddr {
    pub fn parse(s: &str) -> std::result::Result<Self, String> {
        if let Some(path) = s.strip_prefix("unix/") {
            if !path.starts_with('/') || path.len() < 2 {
                return Err("unix admin address must look like unix//run/caddy/admin.sock".into());
            }
            return Ok(Self::Unix(PathBuf::from(path)));
        }
        let rest = s
            .strip_prefix("http://")
            .ok_or("admin_api must start with http:// or unix/")?;
        let rest = rest.strip_suffix('/').unwrap_or(rest);
        if rest.contains('/') || rest.contains('@') || rest.contains('?') || rest.contains('#') {
            return Err("admin_api must not contain a path, credentials or a query".into());
        }
        let (host, port) = if let Some(v6) = rest.strip_prefix('[') {
            let (addr, tail) = v6.split_once(']').ok_or("unterminated IPv6 literal")?;
            let port = tail.strip_prefix(':').ok_or("admin_api needs a port")?;
            (addr.to_string(), port)
        } else {
            let (h, p) = rest.rsplit_once(':').ok_or("admin_api needs a port")?;
            (h.to_string(), p)
        };
        let port: u16 = port.parse().map_err(|_| "invalid port in admin_api")?;
        let loopback = host == "localhost"
            || host
                .parse::<IpAddr>()
                .map(|ip| ip.is_loopback())
                .unwrap_or(false);
        if !loopback {
            return Err(format!(
                "admin_api host `{host}` is not a loopback address; only localhost, 127.0.0.0/8 and ::1 are allowed"
            ));
        }
        let host_port = if host.contains(':') {
            format!("[{host}]:{port}")
        } else {
            format!("{host}:{port}")
        };
        Ok(Self::Tcp {
            connect: host_port.clone(),
            host_port,
        })
    }

    /// Wert für `caddy reload --address`.
    pub fn cli_address(&self) -> String {
        match self {
            Self::Tcp { host_port, .. } => host_port.clone(),
            Self::Unix(p) => format!("unix/{}", p.display()),
        }
    }
}

/// Containername: `[a-zA-Z0-9][a-zA-Z0-9_.-]*`, höchstens 128 Zeichen.
pub fn valid_container_name(s: &str) -> bool {
    let mut chars = s.chars();
    s.len() <= 128
        && chars.next().is_some_and(|c| c.is_ascii_alphanumeric())
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
}

/// Programmname (`docker`) oder absoluter Pfad ohne `..`, NUL und Zeilenumbruch.
pub fn valid_runtime(s: &str) -> bool {
    if s.starts_with('/') {
        s.len() > 1
            && s.len() <= 4096
            && !s.contains(['\0', '\n', '\r'])
            && !s.split('/').any(|c| c == "..")
            && !s.ends_with('/')
    } else {
        s.len() <= 64 && valid_container_name(s)
    }
}

impl Config {
    /// Läuft Caddy in einem Container?
    pub fn caddy_container(&self) -> Option<(&str, &str)> {
        match (&self.caddy.container, &self.caddy.container_runtime) {
            (Some(c), Some(r)) => Some((r.as_str(), c.as_str())),
            _ => None,
        }
    }

    pub fn load(path: &Path) -> std::result::Result<Self, ConfigError> {
        let text = std::fs::read_to_string(path).map_err(|source| ConfigError::Read {
            path: path.to_path_buf(),
            source,
        })?;
        let cfg = Self::from_toml(&text).map_err(|e| match e {
            ConfigError::Parse { source, .. } => ConfigError::Parse {
                path: path.to_path_buf(),
                source,
            },
            other => other,
        })?;
        Ok(cfg)
    }

    pub fn from_toml(text: &str) -> std::result::Result<Self, ConfigError> {
        let cfg: Self = toml::from_str(text).map_err(|source| ConfigError::Parse {
            path: PathBuf::from("<string>"),
            source,
        })?;
        cfg.validate()?;
        Ok(cfg)
    }

    pub fn admin_addr(&self) -> std::result::Result<AdminAddr, ConfigError> {
        AdminAddr::parse(&self.caddy.admin_api).map_err(ConfigError::Invalid)
    }

    pub fn validate(&self) -> std::result::Result<(), ConfigError> {
        let bad = |m: String| Err(ConfigError::Invalid(m));
        if !self.socket_path.is_absolute() {
            return bad("socket_path must be absolute".into());
        }
        if !self.caddy.caddyfile_path.is_absolute() {
            return bad("caddy.caddyfile_path must be absolute".into());
        }
        if self.caddy.binary.is_empty() {
            return bad("caddy.binary must not be empty".into());
        }
        if let Some(d) = &self.caddy.storage_dir {
            if !d.is_absolute() {
                return bad("caddy.storage_dir must be absolute".into());
            }
        }
        if let Some(c) = &self.caddy.container {
            if !valid_container_name(c) {
                return bad(
                    "caddy.container must match [a-zA-Z0-9][a-zA-Z0-9_.-]* (at most 128 characters)"
                        .into(),
                );
            }
            match &self.caddy.container_runtime {
                None => return bad("caddy.container requires caddy.container_runtime".into()),
                Some(r) if !valid_runtime(r) => {
                    return bad(
                        "caddy.container_runtime must be a program name (docker, podman) or an absolute path"
                            .into(),
                    );
                }
                Some(_) => {}
            }
            if self.caddy.reload_method == ReloadMethod::Systemd {
                return bad(
                    "caddy.reload_method = \"systemd\" is not allowed together with caddy.container"
                        .into(),
                );
            }
            let cp = self.caddy.container_caddyfile_path.to_string_lossy();
            if !self.caddy.container_caddyfile_path.is_absolute()
                || cp.contains(['\0', '\n', '\r'])
                || self
                    .caddy
                    .container_caddyfile_path
                    .components()
                    .any(|c| matches!(c, std::path::Component::ParentDir))
            {
                return bad(
                    "caddy.container_caddyfile_path must be an absolute path without `..`".into(),
                );
            }
        } else if self.caddy.container_runtime.is_some() {
            return bad("caddy.container_runtime is set but caddy.container is not".into());
        }
        if let Some(r) = &self.caddy.container_runtime {
            if !valid_runtime(r) {
                return bad(
                    "caddy.container_runtime must be a program name (docker, podman) or an absolute path"
                        .into(),
                );
            }
        }
        if let Err(e) = UnitName::parse(self.caddy.service_unit.as_str()) {
            return bad(format!("caddy.service_unit: {e}"));
        }
        self.admin_addr()?;
        for u in &self.quadlet_users {
            if let Err(e) = LinuxUserName::parse(u.as_str()) {
                return bad(format!("quadlet_users: {e}"));
            }
        }
        for p in &self.drift_paths {
            if !p.starts_with('/') {
                return bad(format!("drift_paths entry `{p}` must be absolute"));
            }
        }
        let l = &self.limits;
        if l.max_connections == 0 || l.max_streams == 0 {
            return bad("limits.max_connections and limits.max_streams must be at least 1".into());
        }
        if [
            l.command_timeout_secs,
            l.long_command_timeout_secs,
            l.request_timeout_secs,
            l.idle_timeout_secs,
        ]
        .contains(&0)
        {
            return bad("limits timeouts must be at least 1 second".into());
        }
        Policy::new(self)?;
        Ok(())
    }
}

/// Aus der Konfiguration kompilierte Allowlists.
#[derive(Debug)]
pub struct Policy {
    units: GlobSet,
    drift: GlobSet,
    quadlet_users: HashSet<String>,
}

impl Policy {
    pub fn new(cfg: &Config) -> std::result::Result<Self, ConfigError> {
        let mut units = GlobSetBuilder::new();
        for p in &cfg.unit_allowlist {
            let g = Glob::new(p)
                .map_err(|e| ConfigError::Invalid(format!("unit_allowlist pattern `{p}`: {e}")))?;
            units.add(g);
        }
        let mut drift = GlobSetBuilder::new();
        for p in &cfg.drift_paths {
            let g = GlobBuilder::new(p)
                .literal_separator(true)
                .build()
                .map_err(|e| ConfigError::Invalid(format!("drift_paths pattern `{p}`: {e}")))?;
            drift.add(g);
        }
        let build_err = |e: globset::Error| ConfigError::Invalid(e.to_string());
        Ok(Self {
            units: units.build().map_err(build_err)?,
            drift: drift.build().map_err(build_err)?,
            quadlet_users: cfg.quadlet_users.iter().cloned().collect(),
        })
    }

    pub fn unit_allowed(&self, unit: &str) -> bool {
        self.units.is_match(unit)
    }

    pub fn drift_allowed(&self, path: &Path) -> bool {
        self.drift.is_match(path)
    }

    /// Löst einen Benutzer des User-Scopes auf. Nur Benutzer aus
    /// `quadlet_users` sind erlaubt.
    pub fn resolve_user(&self, name: &LinuxUserName) -> Result<Identity> {
        if !self.quadlet_users.contains(name.as_str()) {
            return Err(Error::forbidden(format!(
                "user `{name}` is not listed in quadlet_users"
            )));
        }
        let user = User::from_name(name.as_str())
            .map_err(|e| Error::internal(format!("user lookup failed: {e}")))?
            .ok_or_else(|| Error::not_found(format!("user `{name}` does not exist")))?;
        Ok(Identity {
            name: name.to_string(),
            uid: user.uid.as_raw(),
            gid: user.gid.as_raw(),
            home: user.dir,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_safe() {
        let c = Config::from_toml("").unwrap();
        assert!(!c.allow_mutations);
        assert!(c.allowed_peer_uids.is_empty());
        assert!(c.unit_allowlist.is_empty());
        assert_eq!(c.caddy.admin_api, "http://localhost:2019");
    }

    #[test]
    fn shipped_example_is_valid() {
        let c = Config::from_toml(include_str!("../../../deploy/agent.toml.example")).unwrap();
        assert!(!c.allow_mutations);
        assert_eq!(c.unit_allowlist, vec!["caddy.service", "podman-*.service"]);
    }

    #[test]
    fn unknown_fields_are_rejected() {
        assert!(Config::from_toml("allow_mutation = true").is_err());
        assert!(Config::from_toml("[caddy]\nbogus = 1").is_err());
        assert!(Config::from_toml("[limits]\nbogus = 1").is_err());
    }

    #[test]
    fn full_example_parses() {
        let c = Config::from_toml(
            r#"
socket_path = "/run/opspulse/agent.sock"
socket_group = "opspulse"
allowed_peer_uids = [1000]
allow_mutations = true
unit_allowlist = ["caddy.service", "podman-*.service"]
quadlet_users = ["deploy"]
drift_paths = ["/etc/caddy/**", "/etc/ssh/sshd_config"]
[caddy]
reload_method = "systemd"
admin_api = "http://127.0.0.1:2019"
[limits]
max_streams = 2
"#,
        )
        .unwrap();
        assert!(c.allow_mutations);
        assert_eq!(c.caddy.reload_method, ReloadMethod::Systemd);
        assert_eq!(c.limits.max_streams, 2);
    }

    #[test]
    fn invalid_values_are_rejected() {
        assert!(Config::from_toml("socket_path = \"rel/agent.sock\"").is_err());
        assert!(Config::from_toml("quadlet_users = [\"Root\"]").is_err());
        assert!(Config::from_toml("drift_paths = [\"etc/*\"]").is_err());
        assert!(Config::from_toml("unit_allowlist = [\"[\"]").is_err());
        assert!(Config::from_toml("[caddy]\nadmin_api = \"http://example.com:2019\"").is_err());
        assert!(Config::from_toml("[limits]\nmax_connections = 0").is_err());
    }

    #[test]
    fn container_settings() {
        let c = Config::from_toml(
            r#"
[caddy]
container = "proxy-caddy-1"
container_runtime = "docker"
container_caddyfile_path = "/etc/caddy/Caddyfile"
write_mode = "in_place"
"#,
        )
        .unwrap();
        assert_eq!(c.caddy_container(), Some(("docker", "proxy-caddy-1")));
        assert_eq!(c.caddy.write_mode, WriteMode::InPlace);
        // Standard: kein Container, atomares Schreiben.
        let d = Config::from_toml("").unwrap();
        assert_eq!(d.caddy_container(), None);
        assert_eq!(d.caddy.write_mode, WriteMode::Rename);
        // Absoluter Pfad als Runtime.
        assert!(
            Config::from_toml(
                "[caddy]\ncontainer = \"c\"\ncontainer_runtime = \"/usr/bin/podman\""
            )
            .is_ok()
        );
    }

    #[test]
    fn invalid_container_settings_are_rejected() {
        let with = |extra: &str| format!("[caddy]\n{extra}");
        // Runtime fehlt.
        assert!(Config::from_toml(&with("container = \"c\"")).is_err());
        // Runtime ohne Container.
        assert!(Config::from_toml(&with("container_runtime = \"docker\"")).is_err());
        // systemd-Reload im Container.
        assert!(
            Config::from_toml(&with(
                "container = \"c\"\ncontainer_runtime = \"docker\"\nreload_method = \"systemd\""
            ))
            .is_err()
        );
        for bad in ["-rm", "a b", "a;b", "", "a/b", "ä", "_x"] {
            assert!(
                Config::from_toml(&with(&format!(
                    "container = \"{bad}\"\ncontainer_runtime = \"docker\""
                )))
                .is_err(),
                "container {bad:?}"
            );
        }
        assert!(
            Config::from_toml(&with(&format!(
                "container = \"{}\"\ncontainer_runtime = \"docker\"",
                "a".repeat(129)
            )))
            .is_err()
        );
        for bad in [
            "rel/docker",
            "-docker",
            "/usr/../bin/docker",
            "/",
            "dock er",
            "a/b",
        ] {
            assert!(
                Config::from_toml(&with(&format!(
                    "container = \"c\"\ncontainer_runtime = \"{bad}\""
                )))
                .is_err(),
                "runtime {bad:?}"
            );
        }
        for bad in ["etc/caddy/Caddyfile", "/etc/../x"] {
            assert!(
                Config::from_toml(&with(&format!(
                    "container = \"c\"\ncontainer_runtime = \"docker\"\ncontainer_caddyfile_path = \"{bad}\""
                )))
                .is_err(),
                "path {bad:?}"
            );
        }
        assert!(Config::from_toml(&with("write_mode = \"copy\"")).is_err());
    }

    #[test]
    fn admin_api_parsing() {
        assert_eq!(
            AdminAddr::parse("http://localhost:2019")
                .unwrap()
                .cli_address(),
            "localhost:2019"
        );
        assert!(AdminAddr::parse("http://127.0.0.1:2020").is_ok());
        assert_eq!(
            AdminAddr::parse("http://[::1]:2019").unwrap().cli_address(),
            "[::1]:2019"
        );
        assert_eq!(
            AdminAddr::parse("unix//run/caddy/admin.sock").unwrap(),
            AdminAddr::Unix(PathBuf::from("/run/caddy/admin.sock"))
        );
        for bad in [
            "https://localhost:2019",
            "http://localhost",
            "http://10.0.0.5:2019",
            "http://localhost:2019/config",
            "http://user@localhost:2019",
            "unix/run/x.sock",
            "localhost:2019",
        ] {
            assert!(AdminAddr::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn policy_globs() {
        let c = Config::from_toml(
            r#"
unit_allowlist = ["caddy.service", "podman-*.service"]
drift_paths = ["/etc/caddy/**", "/etc/ssh/*.conf"]
quadlet_users = ["deploy"]
"#,
        )
        .unwrap();
        let p = Policy::new(&c).unwrap();
        assert!(p.unit_allowed("caddy.service"));
        assert!(p.unit_allowed("podman-web.service"));
        assert!(!p.unit_allowed("sshd.service"));
        assert!(!p.unit_allowed("caddy.timer"));
        assert!(p.drift_allowed(Path::new("/etc/caddy/Caddyfile")));
        assert!(p.drift_allowed(Path::new("/etc/caddy/conf.d/a.conf")));
        assert!(p.drift_allowed(Path::new("/etc/ssh/ssh_config.conf")));
        assert!(!p.drift_allowed(Path::new("/etc/ssh/sub/x.conf")));
        assert!(!p.drift_allowed(Path::new("/etc/shadow")));
        let other = LinuxUserName::parse("other").unwrap();
        assert!(matches!(p.resolve_user(&other), Err(Error::Forbidden(_))));
    }
}
