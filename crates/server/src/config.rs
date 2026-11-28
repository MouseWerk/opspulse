//! Laufzeitkonfiguration aus Kommandozeile und Umgebung.

use std::net::SocketAddr;
use std::path::PathBuf;

use base64::Engine;
use clap::Parser;

#[derive(Debug, Clone, Parser)]
#[command(name = "opspulse-server", version, about = "OpsPulse web UI and API")]
pub struct Config {
    /// Adresse, auf der der HTTP-Server lauscht.
    #[arg(long, env = "OPSPULSE_LISTEN", default_value = "0.0.0.0:7480")]
    pub listen: SocketAddr,

    /// Datenverzeichnis (SQLite-Datei, File-Drop-Ablage).
    #[arg(long, env = "OPSPULSE_DATA_DIR", default_value = "/data")]
    pub data_dir: PathBuf,

    /// Unix-Socket des Host-Agents.
    #[arg(long, env = "OPSPULSE_AGENT_SOCKET", default_value = opspulse_shared::DEFAULT_AGENT_SOCKET)]
    pub agent_socket: PathBuf,

    /// Podman- (oder Docker-kompatibler) API-Socket. Leer: Container-Modul aus.
    #[arg(
        long,
        env = "OPSPULSE_PODMAN_SOCKET",
        default_value = "/run/podman/podman.sock"
    )]
    pub podman_socket: String,

    /// 32 Byte, Base64. Verschlüsselt Zugangsdaten der Benachrichtigungsziele.
    #[arg(long, env = "OPSPULSE_SECRET_KEY", hide_env_values = true)]
    pub secret_key: String,

    /// Öffentliche Basis-URL für Ping-Links und Kurzlinks, z. B. `https://ops.example.internal`.
    /// Leer: aus dem Host-Header der Anfrage abgeleitet.
    #[arg(long, env = "OPSPULSE_PUBLIC_URL", default_value = "")]
    pub public_url: String,

    /// Session-Cookie nur über HTTPS senden. Bei direktem Zugriff über HTTP
    /// (z. B. im VPN) auf `false` setzen.
    #[arg(long, env = "OPSPULSE_COOKIE_SECURE", default_value_t = true, action = clap::ArgAction::Set)]
    pub cookie_secure: bool,

    /// Schaltet alle verändernden Host-Aktionen ab (Container, Units, Caddy, Quadlets).
    #[arg(long, env = "OPSPULSE_READ_ONLY", default_value_t = false, action = clap::ArgAction::Set)]
    pub read_only: bool,

    /// `X-Forwarded-For` des vorgeschalteten Proxys als Client-IP verwenden.
    #[arg(long, env = "OPSPULSE_TRUST_PROXY", default_value_t = false, action = clap::ArgAction::Set)]
    pub trust_proxy: bool,

    /// Benutzername des ersten Admins, falls noch keiner existiert.
    #[arg(long, env = "OPSPULSE_ADMIN_USERNAME", default_value = "admin")]
    pub admin_username: String,

    /// Startpasswort des ersten Admins. Leer: zufällig erzeugt und einmal geloggt.
    #[arg(
        long,
        env = "OPSPULSE_ADMIN_PASSWORD",
        default_value = "",
        hide_env_values = true
    )]
    pub admin_password: String,

    /// Größte Datei im File-Drop in MiB.
    #[arg(long, env = "OPSPULSE_MAX_UPLOAD_MB", default_value_t = 1024)]
    pub max_upload_mb: u64,

    /// Sitzungsdauer in Stunden ohne Aktivität.
    #[arg(long, env = "OPSPULSE_SESSION_IDLE_HOURS", default_value_t = 12)]
    pub session_idle_hours: i64,

    /// Log-Format: `json` oder `pretty`.
    #[arg(long, env = "OPSPULSE_LOG_FORMAT", default_value = "json")]
    pub log_format: String,
}

impl Config {
    pub fn database_path(&self) -> PathBuf {
        self.data_dir.join("opspulse.db")
    }

    pub fn files_dir(&self) -> PathBuf {
        self.data_dir.join("files")
    }

    pub fn max_upload_bytes(&self) -> u64 {
        self.max_upload_mb.saturating_mul(1024 * 1024)
    }

    pub fn podman_enabled(&self) -> bool {
        !self.podman_socket.trim().is_empty()
    }

    /// Dekodiert und prüft den Geheimschlüssel.
    pub fn secret_key_bytes(&self) -> anyhow::Result<[u8; 32]> {
        let raw = base64::engine::general_purpose::STANDARD
            .decode(self.secret_key.trim())
            .map_err(|e| anyhow::anyhow!("OPSPULSE_SECRET_KEY is not valid base64: {e}"))?;
        raw.try_into().map_err(|v: Vec<u8>| {
            anyhow::anyhow!(
                "OPSPULSE_SECRET_KEY must decode to 32 bytes, got {}",
                v.len()
            )
        })
    }
}
