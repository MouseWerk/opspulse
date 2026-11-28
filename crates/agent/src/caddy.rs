//! Caddy: Status, Caddyfile lesen, prüfen, anwenden, Zertifikate.

use std::path::{Path, PathBuf};
use std::time::Duration;

use chrono::{DateTime, Utc};
use opspulse_shared::model::caddy::{
    CaddyApplyResult, CaddyConfigFile, CaddyStatus, CaddyValidation, CertificateIssuerKind,
    MAX_CADDYFILE_BYTES, ManagedCertificate, ReloadMethod,
};
use opspulse_shared::names::{Scope, Sha256Hex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use x509_parser::extensions::GeneralName;
use x509_parser::prelude::{FromDer, X509Certificate};

use crate::config::{AdminAddr, Config, Policy, WriteMode};
use crate::error::{Error, Result};
use crate::exec::{Cmd, Output, truncate_utf8, which};
use crate::fsio::{self, WriteOpts};
use crate::{selinux, systemd};

/// Obergrenze der Ausgabe von `caddy validate` (64 KiB).
const MAX_VALIDATION_OUTPUT: usize = 64 * 1024;
const MAX_CERTIFICATES: usize = 5000;

fn binary(cfg: &Config) -> Result<String> {
    which(&cfg.caddy.binary)
        .map(|p| p.to_string_lossy().into_owned())
        .ok_or_else(|| {
            Error::unsupported(format!(
                "caddy binary `{}` is not installed on this host",
                cfg.caddy.binary
            ))
        })
}

// --- Container-Modus -----------------------------------------------------------------------

/// Exit-Codes von `docker exec`/`podman exec`, die nicht von `caddy` stammen:
/// 125 (Daemon-Fehler), 126 (nicht ausführbar), 127 (nicht gefunden).
const EXEC_INFRA_CODES: [i32; 3] = [125, 126, 127];

/// Argumente für `<rt> exec [-i] <container> <tail...>`.
pub fn exec_args(container: &str, stdin: bool, tail: &[&str]) -> Vec<String> {
    let mut v = vec!["exec".to_string()];
    if stdin {
        v.push("-i".into());
    }
    v.push(container.to_string());
    v.extend(tail.iter().map(|s| (*s).to_string()));
    v
}

/// `<rt> inspect --format {{.State.Running}} <container>`.
pub fn inspect_args(container: &str) -> Vec<String> {
    vec![
        "inspect".into(),
        "--format".into(),
        "{{.State.Running}}".into(),
        container.to_string(),
    ]
}

/// Prüfen ohne Shell: die Caddyfile kommt über stdin. Relative `import`-Pfade
/// lösen sich dann gegen `/dev` auf (nicht gegen die echte Caddyfile); Snippets
/// und `import` mit absolutem Pfad funktionieren.
pub fn validate_tail() -> [&'static str; 6] {
    [
        "caddy",
        "adapt",
        "--config",
        "/dev/stdin",
        "--adapter",
        "caddyfile",
    ]
}

/// `caddy reload` im Container. Ohne `--address`: Caddy nimmt die Admin-Adresse
/// aus der Konfiguration im Container (Standard `localhost:2019`); die Adresse
/// aus `caddy.admin_api` gilt für den Host und passt dort nicht zwingend.
pub fn reload_tail(container_caddyfile: &str) -> Vec<String> {
    vec![
        "caddy".into(),
        "reload".into(),
        "--config".into(),
        container_caddyfile.to_string(),
        "--adapter".into(),
        "caddyfile".into(),
    ]
}

/// Programm für Container-Aufrufe; `HOME` braucht die docker-CLI.
fn runtime_cmd(runtime: &str, timeout: Duration) -> Cmd {
    Cmd::new(runtime, timeout).env("HOME", "/root")
}

async fn container_running(cfg: &Config, runtime: &str, container: &str) -> Result<bool> {
    let out = runtime_cmd(runtime, cfg.limits.command_timeout())
        .args(inspect_args(container))
        .run()
        .await?;
    Ok(out.success() && out.stdout_text().trim() == "true")
}

async fn require_running(cfg: &Config, runtime: &str, container: &str) -> Result<()> {
    if container_running(cfg, runtime, container).await? {
        Ok(())
    } else {
        Err(Error::command_failed(
            format!("the Caddy container `{container}` is not running"),
            None,
        ))
    }
}

/// Weist Fehler der Container-Laufzeit selbst (nicht von `caddy`) ab.
fn check_exec_infra(out: &Output, what: &str) -> Result<()> {
    if out.status.is_none_or(|c| EXEC_INFRA_CODES.contains(&c)) {
        let text = out.combined_text();
        return Err(Error::command_failed(
            format!("{what} failed: {}", text.trim()),
            Some(serde_json::json!({ "exit_code": out.status, "output": text })),
        ));
    }
    Ok(())
}

async fn validate_in_container(
    cfg: &Config,
    runtime: &str,
    container: &str,
    content: &str,
) -> Result<CaddyValidation> {
    require_running(cfg, runtime, container).await?;
    let out = runtime_cmd(runtime, cfg.limits.command_timeout())
        .args(exec_args(container, true, &validate_tail()))
        .arg("--validate")
        .stdin_bytes(content.as_bytes())
        .max_output(4 * MAX_VALIDATION_OUTPUT)
        .run()
        .await?;
    check_exec_infra(&out, "validating the Caddyfile in the container")?;
    // `caddy adapt` schreibt die ganze JSON-Konfiguration nach stdout, mit schon
    // eingesetzten `{$VAR}`-Werten (Geheimnisse). Nur stderr (Fehler, Warnungen) ist Ausgabe.
    let mut output = out.stderr_text();
    truncate_utf8(&mut output, MAX_VALIDATION_OUTPUT);
    Ok(CaddyValidation {
        valid: out.success(),
        warnings: extract_warnings(&output),
        output,
    })
}

/// Schreibt die Caddyfile auf dem Host in der konfigurierten Weise.
fn write_caddyfile(mode: WriteMode, path: &Path, bytes: &[u8], opts: WriteOpts) -> Result<()> {
    match mode {
        WriteMode::Rename => fsio::atomic_write(path, bytes, opts),
        WriteMode::InPlace => fsio::write_in_place(path, bytes, opts),
    }
}

// --- Parser und Hilfen (rein) ----------------------------------------------------------

/// `v2.8.4 h1:abc=` wird zu `v2.8.4`.
pub fn parse_version(output: &str) -> Option<String> {
    output
        .lines()
        .next()?
        .split_whitespace()
        .next()
        .map(str::to_string)
}

/// Warnungen aus der Ausgabe von `caddy validate`.
pub fn extract_warnings(output: &str) -> Vec<String> {
    output
        .lines()
        .filter(|l| {
            l.contains("not formatted")
                || l.contains("\"level\":\"warn\"")
                || l.contains("WARN")
                || l.contains("level=warn")
        })
        .map(|l| l.trim().to_string())
        .collect()
}

pub fn issuer_kind(dir_name: &str) -> CertificateIssuerKind {
    if dir_name.starts_with("acme") {
        CertificateIssuerKind::Acme
    } else if dir_name == "local" {
        CertificateIssuerKind::Internal
    } else {
        CertificateIssuerKind::Other
    }
}

fn ip_text(bytes: &[u8]) -> Option<String> {
    match bytes.len() {
        4 => Some(std::net::Ipv4Addr::new(bytes[0], bytes[1], bytes[2], bytes[3]).to_string()),
        16 => {
            let mut a = [0u8; 16];
            a.copy_from_slice(bytes);
            Some(std::net::Ipv6Addr::from(a).to_string())
        }
        _ => None,
    }
}

/// Liest das erste Zertifikat aus einer PEM-Datei.
pub fn parse_certificate(
    pem: &[u8],
    issuer_dir: &str,
    storage_path: &str,
) -> Option<ManagedCertificate> {
    let (_, block) = x509_parser::pem::parse_x509_pem(pem).ok()?;
    let (_, cert) = X509Certificate::from_der(&block.contents).ok()?;
    let mut subjects: Vec<String> = Vec::new();
    if let Ok(Some(san)) = cert.subject_alternative_name() {
        for n in &san.value.general_names {
            match n {
                GeneralName::DNSName(d) => subjects.push((*d).to_string()),
                GeneralName::IPAddress(b) => subjects.extend(ip_text(b)),
                _ => {}
            }
        }
    }
    if subjects.is_empty() {
        subjects.extend(
            cert.subject()
                .iter_common_name()
                .filter_map(|cn| cn.as_str().ok().map(str::to_string)),
        );
    }
    let issuer = cert
        .issuer()
        .iter_common_name()
        .find_map(|cn| cn.as_str().ok().map(str::to_string))
        .unwrap_or_else(|| cert.issuer().to_string());
    let validity = cert.validity();
    Some(ManagedCertificate {
        subjects,
        issuer,
        issuer_kind: issuer_kind(issuer_dir),
        not_before: DateTime::from_timestamp(validity.not_before.timestamp(), 0)?,
        not_after: DateTime::from_timestamp(validity.not_after.timestamp(), 0)?,
        serial_hex: cert.tbs_certificate.serial.to_str_radix(16),
        storage_path: storage_path.to_string(),
    })
}

/// Mögliche Speicherorte, in der Reihenfolge der Suche.
pub fn storage_candidates(
    configured: Option<&Path>,
    xdg_data_home: Option<&str>,
    extra_home: Option<&Path>,
) -> Vec<PathBuf> {
    if let Some(p) = configured {
        return vec![p.to_path_buf()];
    }
    let mut v = vec![PathBuf::from("/var/lib/caddy/.local/share/caddy")];
    if let Some(x) = xdg_data_home.filter(|x| x.starts_with('/')) {
        v.push(Path::new(x).join("caddy"));
    }
    if let Some(h) = extra_home {
        v.push(h.join(".local/share/caddy"));
    }
    v
}

fn find_storage(cfg: &Config) -> Option<PathBuf> {
    let xdg = std::env::var("XDG_DATA_HOME").ok();
    storage_candidates(
        cfg.caddy.storage_dir.as_deref(),
        xdg.as_deref(),
        Some(Path::new("/root")),
    )
    .into_iter()
    .find(|p| p.join("certificates").is_dir())
}

/// Sammelt `<storage>/certificates/<issuer>/<domain>/<domain>.crt`.
fn collect_certificates(storage: &Path) -> Vec<ManagedCertificate> {
    let mut out = Vec::new();
    let subdirs = |p: &Path| -> Vec<PathBuf> {
        std::fs::read_dir(p)
            .into_iter()
            .flatten()
            .flatten()
            // Keine Symlinks: file_type() folgt ihnen nicht.
            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
            .map(|e| e.path())
            .collect()
    };
    for issuer_dir in subdirs(&storage.join("certificates")) {
        let issuer_name = issuer_dir
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        for domain_dir in subdirs(&issuer_dir) {
            let Ok(files) = std::fs::read_dir(&domain_dir) else {
                continue;
            };
            for f in files.flatten() {
                let path = f.path();
                if path.extension().is_none_or(|e| e != "crt") {
                    continue;
                }
                let Ok(Some((bytes, _))) = fsio::read_regular(&path, 1024 * 1024) else {
                    continue;
                };
                if let Some(c) = parse_certificate(&bytes, &issuer_name, &path.to_string_lossy()) {
                    out.push(c);
                }
                if out.len() >= MAX_CERTIFICATES {
                    return out;
                }
            }
        }
    }
    out.sort_by_key(|c| c.not_after);
    out
}

pub async fn certificates(cfg: &Config) -> Result<Vec<ManagedCertificate>> {
    let storage = find_storage(cfg).ok_or_else(|| {
        Error::unsupported(
            "no Caddy certificate storage found (set caddy.storage_dir in the agent configuration)",
        )
    })?;
    tokio::task::spawn_blocking(move || collect_certificates(&storage))
        .await
        .map_err(|e| Error::internal(format!("certificate scan failed: {e}")))
}

// --- Admin-API (nur Erreichbarkeit) ------------------------------------------------------

async fn probe<S>(mut stream: S, host: &str) -> bool
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    let req = format!("GET /config/ HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n");
    if stream.write_all(req.as_bytes()).await.is_err() {
        return false;
    }
    let mut head = [0u8; 16];
    let mut n = 0;
    while n < head.len() {
        match stream.read(&mut head[n..]).await {
            Ok(0) | Err(_) => break,
            Ok(k) => n += k,
        }
    }
    head[..n].starts_with(b"HTTP/1.")
}

/// Antwortet die Admin-API mit irgendeiner HTTP-Antwort?
pub async fn admin_reachable(addr: &AdminAddr) -> bool {
    let attempt = async {
        match addr {
            AdminAddr::Tcp { host_port, connect } => {
                let s = tokio::net::TcpStream::connect(connect).await.ok()?;
                Some(probe(s, host_port).await)
            }
            AdminAddr::Unix(p) => {
                let s = tokio::net::UnixStream::connect(p).await.ok()?;
                Some(probe(s, "localhost").await)
            }
        }
    };
    matches!(
        tokio::time::timeout(Duration::from_secs(3), attempt).await,
        Ok(Some(true))
    )
}

// --- Operationen -----------------------------------------------------------------------------

pub async fn status(cfg: &Config, policy: &Policy) -> Result<CaddyStatus> {
    let container = cfg.caddy_container();
    let installed = match container {
        // Im Container gilt Caddy als vorhanden, wenn der Container läuft.
        Some((rt, c)) => container_running(cfg, rt, c).await.unwrap_or(false),
        None => which(&cfg.caddy.binary).is_some(),
    };
    let version = if installed {
        let cmd = match container {
            Some((rt, c)) => runtime_cmd(rt, Duration::from_secs(10)).args(exec_args(
                c,
                false,
                &["caddy", "version"],
            )),
            None => Cmd::new(&cfg.caddy.binary, Duration::from_secs(10)).arg("version"),
        };
        match cmd.run().await {
            Ok(o) if o.success() => parse_version(&o.stdout_text()),
            _ => None,
        }
    } else {
        None
    };
    // Im Container-Modus gibt es keine Caddy-Unit auf dem Host.
    let service_state = if container.is_none() && systemd::available() {
        systemd::active_state(cfg, policy, &Scope::System, &cfg.caddy.service_unit).await
    } else {
        None
    };
    let admin = cfg.admin_addr().ok();
    let admin_api_reachable = match &admin {
        Some(a) => admin_reachable(a).await,
        None => false,
    };
    Ok(CaddyStatus {
        installed,
        version,
        service_state,
        admin_api_reachable,
        caddyfile_path: cfg.caddy.caddyfile_path.display().to_string(),
    })
}

fn read_current(path: &Path) -> Result<Option<(Vec<u8>, std::fs::Metadata)>> {
    fsio::read_regular(path, MAX_CADDYFILE_BYTES)
}

pub async fn read_config(cfg: &Config) -> Result<CaddyConfigFile> {
    let path = cfg.caddy.caddyfile_path.clone();
    tokio::task::spawn_blocking(move || {
        let (bytes, meta) = read_current(&path)?
            .ok_or_else(|| Error::not_found(format!("{} does not exist", path.display())))?;
        let content = String::from_utf8(bytes)
            .map_err(|_| Error::invalid("the Caddyfile is not valid UTF-8"))?;
        Ok(CaddyConfigFile {
            path: path.display().to_string(),
            sha256: Sha256Hex::digest(content.as_bytes()),
            content,
            modified_at: fsio::mtime_of(&meta),
        })
    })
    .await
    .map_err(|e| Error::internal(format!("read task failed: {e}")))?
}

fn check_caddyfile_text(content: &str) -> Result<()> {
    if content.len() > MAX_CADDYFILE_BYTES {
        return Err(Error::PayloadTooLarge(format!(
            "the Caddyfile exceeds {MAX_CADDYFILE_BYTES} bytes"
        )));
    }
    if content.contains('\0') {
        return Err(Error::invalid("the Caddyfile must not contain NUL bytes"));
    }
    Ok(())
}

/// Prüft eine Caddyfile in einem privaten temporären Verzeichnis (0700).
pub async fn validate(cfg: &Config, content: &str) -> Result<CaddyValidation> {
    check_caddyfile_text(content)?;
    if let Some((rt, c)) = cfg.caddy_container() {
        return validate_in_container(cfg, rt, c, content).await;
    }
    let bin = binary(cfg)?;
    let dir = tempfile::Builder::new()
        .prefix("opspulse-caddy-")
        .tempdir()
        .map_err(Error::from)?;
    let file = dir.path().join("Caddyfile");
    tokio::fs::write(&file, content).await?;
    let home = dir.path().to_string_lossy().into_owned();
    let out = Cmd::new(bin, cfg.limits.command_timeout())
        .arg("validate")
        .arg("--config")
        .arg(&file)
        .args(["--adapter", "caddyfile"])
        .cwd(dir.path())
        // Caddy soll nichts außerhalb des Prüfverzeichnisses anlegen.
        .env("HOME", home.clone())
        .env("XDG_DATA_HOME", home.clone())
        .env("XDG_CONFIG_HOME", home)
        .max_output(4 * MAX_VALIDATION_OUTPUT)
        .run()
        .await?;
    let mut output = out.combined_text();
    truncate_utf8(&mut output, MAX_VALIDATION_OUTPUT);
    Ok(CaddyValidation {
        valid: out.success(),
        warnings: extract_warnings(&output),
        output,
    })
}

async fn reload(cfg: &Config) -> Result<()> {
    if let Some((rt, c)) = cfg.caddy_container() {
        require_running(cfg, rt, c).await?;
        let path = cfg.caddy.container_caddyfile_path.to_string_lossy();
        let out = runtime_cmd(rt, cfg.limits.command_timeout())
            .args(exec_args(c, false, &[]))
            .args(reload_tail(&path))
            .run()
            .await?;
        return if out.success() {
            Ok(())
        } else {
            Err(Error::command_failed(
                format!("caddy reload failed: {}", out.combined_text().trim()),
                Some(serde_json::json!({ "exit_code": out.status, "output": out.combined_text() })),
            ))
        };
    }
    match cfg.caddy.reload_method {
        ReloadMethod::AdminApi => {
            let bin = binary(cfg)?;
            let addr = cfg
                .admin_addr()
                .map_err(|e| Error::internal(e.to_string()))?;
            let out = Cmd::new(bin, cfg.limits.command_timeout())
                .arg("reload")
                .arg("--config")
                .arg(&cfg.caddy.caddyfile_path)
                .args(["--adapter", "caddyfile", "--address"])
                .arg(addr.cli_address())
                .run()
                .await?;
            if out.success() {
                Ok(())
            } else {
                Err(Error::command_failed(
                    format!("caddy reload failed: {}", out.combined_text().trim()),
                    Some(
                        serde_json::json!({ "exit_code": out.status, "output": out.combined_text() }),
                    ),
                ))
            }
        }
        ReloadMethod::Systemd => {
            systemd::reload_system_unit_and_wait(
                &cfg.caddy.service_unit,
                cfg.limits.command_timeout(),
            )
            .await
        }
    }
}

pub async fn apply(
    cfg: &Config,
    caddyfile: String,
    expected: Option<Sha256Hex>,
) -> Result<CaddyApplyResult> {
    check_caddyfile_text(&caddyfile)?;
    let path = cfg.caddy.caddyfile_path.clone();

    // 1. Optimistische Sperre.
    let current = {
        let p = path.clone();
        tokio::task::spawn_blocking(move || read_current(&p))
            .await
            .map_err(|e| Error::internal(format!("read task failed: {e}")))??
    };
    let previous_bytes = current.map(|(b, _)| b);
    let previous_sha = previous_bytes.as_ref().map(Sha256Hex::digest);
    if previous_sha != expected {
        return Err(Error::conflict(format!(
            "the Caddyfile changed since it was read (expected {}, found {})",
            expected.as_ref().map_or("none", |s| s.as_str()),
            previous_sha.as_ref().map_or("no file", |s| s.as_str())
        )));
    }

    // 2. Prüfen.
    let validation = validate(cfg, &caddyfile).await?;
    if !validation.valid {
        return Err(Error::validation(
            "caddy validate rejected the configuration",
            serde_json::json!({ "output": validation.output, "warnings": validation.warnings }),
        ));
    }

    // 3. Schreiben (atomar per rename oder in place, je nach write_mode).
    let new_sha = Sha256Hex::digest(caddyfile.as_bytes());
    // Eine neue Datei gehört root, auch wenn der Agent mit einer anderen Gruppe läuft.
    let opts = WriteOpts {
        mode: None,
        owner: previous_sha.is_none().then_some((0, 0)),
    };
    let write_mode = cfg.caddy.write_mode;
    let write = |bytes: Vec<u8>| {
        let p = path.clone();
        async move {
            tokio::task::spawn_blocking(move || write_caddyfile(write_mode, &p, &bytes, opts))
                .await
                .map_err(|e| Error::internal(format!("write task failed: {e}")))?
        }
    };
    write(caddyfile.clone().into_bytes()).await?;
    selinux::restorecon(cfg, &path).await;

    // 4. Neu laden; bei Fehler den alten Stand wiederherstellen und erneut laden.
    if let Err(reload_err) = reload(cfg).await {
        let restore = match previous_bytes {
            Some(old) => write(old).await,
            None => {
                let p = path.clone();
                tokio::task::spawn_blocking(move || std::fs::remove_file(p).map_err(Error::from))
                    .await
                    .map_err(|e| Error::internal(format!("remove task failed: {e}")))?
            }
        };
        selinux::restorecon(cfg, &path).await;
        let (restored, second_reload) = match &restore {
            Ok(()) => (
                true,
                // Ohne vorige Datei gibt es nichts, das man neu laden könnte.
                if previous_sha.is_some() {
                    Some(reload(cfg).await.map_err(|e| e.to_string()).err())
                } else {
                    None
                },
            ),
            Err(_) => (false, None),
        };
        tracing::error!(error = %reload_err, restored, "caddy reload failed after apply");
        let details = serde_json::json!({
            "reload_error": reload_err.to_string(),
            "previous_file_restored": restored,
            "restore_error": restore.err().map(|e| e.to_string()),
            "reload_after_restore_error": second_reload.flatten(),
        });
        return Err(Error::command_failed(
            format!(
                "reloading Caddy failed ({reload_err}); {}",
                if restored {
                    "the previous Caddyfile was restored"
                } else {
                    "restoring the previous Caddyfile failed"
                }
            ),
            Some(details),
        ));
    }

    Ok(CaddyApplyResult {
        previous_sha256: previous_sha,
        new_sha256: new_sha,
        validation,
        reload_method: cfg.caddy.reload_method,
        applied_at: Utc::now(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const CERT: &str = include_str!("../tests/data/test-cert.pem");

    #[test]
    fn version_line() {
        assert_eq!(
            parse_version("v2.8.4 h1:Ao/o/uk/fuKt1cMqlhIIQ4qKU0kVcsCoOIaVeHNiYKE=\n").as_deref(),
            Some("v2.8.4")
        );
        assert_eq!(parse_version(""), None);
    }

    #[test]
    fn validation_warnings() {
        let out = r#"{"level":"info","ts":1.0,"msg":"using config from file","file":"/tmp/x/Caddyfile"}
{"level":"warn","ts":1.0,"logger":"caddyfile","msg":"Caddyfile input is not formatted; run 'caddy fmt --overwrite' to fix inconsistencies","file":"/tmp/x/Caddyfile","line":2}
Valid configuration
"#;
        let w = extract_warnings(out);
        assert_eq!(w.len(), 1);
        assert!(w[0].contains("not formatted"));
        assert!(extract_warnings("Valid configuration\n").is_empty());
    }

    #[test]
    fn issuer_kinds() {
        assert_eq!(
            issuer_kind("acme-v02.api.letsencrypt.org-directory"),
            CertificateIssuerKind::Acme
        );
        assert_eq!(
            issuer_kind("acme.zerossl.com-v2-DV90"),
            CertificateIssuerKind::Acme
        );
        assert_eq!(issuer_kind("local"), CertificateIssuerKind::Internal);
        assert_eq!(issuer_kind("my-corp-ca"), CertificateIssuerKind::Other);
    }

    #[test]
    fn certificate_parsing() {
        let c = parse_certificate(
            CERT.as_bytes(),
            "local",
            "/x/local/example.com/example.com.crt",
        )
        .unwrap();
        assert_eq!(
            c.subjects,
            vec!["example.com", "*.example.com", "192.0.2.1"]
        );
        assert_eq!(c.issuer, "Test Issuer CA");
        assert_eq!(c.issuer_kind, CertificateIssuerKind::Internal);
        assert_eq!(c.not_before.timestamp(), 1_795_858_366);
        assert_eq!(c.not_after.timestamp(), 2_111_218_366);
        assert_eq!(c.serial_hex.to_uppercase(), "1A2B3C");
        assert!(parse_certificate(b"not a pem", "local", "x").is_none());
    }

    #[test]
    fn certificate_directory_walk() {
        let d = tempfile::tempdir().unwrap();
        let dom = d
            .path()
            .join("certificates/acme-v02.api.letsencrypt.org-directory/example.com");
        std::fs::create_dir_all(&dom).unwrap();
        std::fs::write(dom.join("example.com.crt"), CERT).unwrap();
        std::fs::write(dom.join("example.com.key"), "secret").unwrap();
        std::fs::write(dom.join("example.com.json"), "{}").unwrap();
        let certs = collect_certificates(d.path());
        assert_eq!(certs.len(), 1);
        assert_eq!(certs[0].issuer_kind, CertificateIssuerKind::Acme);
        assert!(certs[0].storage_path.ends_with("example.com.crt"));
    }

    #[test]
    fn storage_search_order() {
        let c = storage_candidates(None, Some("/srv/data"), Some(Path::new("/root")));
        assert_eq!(c[0], PathBuf::from("/var/lib/caddy/.local/share/caddy"));
        assert_eq!(c[1], PathBuf::from("/srv/data/caddy"));
        assert_eq!(c[2], PathBuf::from("/root/.local/share/caddy"));
        assert_eq!(
            storage_candidates(Some(Path::new("/x")), Some("/srv"), None),
            vec![PathBuf::from("/x")]
        );
        assert_eq!(storage_candidates(None, Some("relative"), None).len(), 1);
    }

    #[tokio::test]
    async fn reachability_probe_speaks_http() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            if let Ok((mut s, _)) = listener.accept().await {
                let mut buf = [0u8; 512];
                let _ = s.read(&mut buf).await;
                let _ = s
                    .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}")
                    .await;
            }
        });
        let addr = AdminAddr::parse(&format!("http://127.0.0.1:{port}")).unwrap();
        assert!(admin_reachable(&addr).await);
        let closed = AdminAddr::parse("http://127.0.0.1:1").unwrap();
        assert!(!admin_reachable(&closed).await);
    }

    #[tokio::test]
    async fn apply_rejects_stale_hash_before_validating() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("Caddyfile");
        std::fs::write(&path, "example.com {\n}\n").unwrap();
        let mut cfg = Config::default();
        cfg.caddy.caddyfile_path = path.clone();
        // Kein Hash bei bestehender Datei.
        let err = apply(&cfg, "a.test {\n}\n".into(), None).await.unwrap_err();
        assert!(matches!(err, Error::Conflict(_)));
        // Falscher Hash.
        let wrong = Sha256Hex::digest("other");
        let err = apply(&cfg, "a.test {\n}\n".into(), Some(wrong))
            .await
            .unwrap_err();
        assert!(matches!(err, Error::Conflict(_)));
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "example.com {\n}\n"
        );
        // Gültiger Hash, aber kein Caddy installiert: Unsupported, Datei bleibt.
        cfg.caddy.binary = "/nonexistent/caddy".into();
        let right = Sha256Hex::digest("example.com {\n}\n");
        let err = apply(&cfg, "a.test {\n}\n".into(), Some(right))
            .await
            .unwrap_err();
        assert!(matches!(err, Error::Unsupported(_)));
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "example.com {\n}\n"
        );
    }

    #[tokio::test]
    async fn read_config_reports_hash() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("Caddyfile");
        std::fs::write(&path, "x.test {\n}\n").unwrap();
        let mut cfg = Config::default();
        cfg.caddy.caddyfile_path = path;
        let f = read_config(&cfg).await.unwrap();
        assert_eq!(f.sha256, Sha256Hex::digest("x.test {\n}\n"));
        cfg.caddy.caddyfile_path = d.path().join("missing");
        assert!(matches!(read_config(&cfg).await, Err(Error::NotFound(_))));
    }

    #[tokio::test]
    async fn validate_rejects_nul_and_oversize() {
        let cfg = Config::default();
        assert!(matches!(
            validate(&cfg, "a\0b").await,
            Err(Error::InvalidRequest(_))
        ));
        let big = "a".repeat(MAX_CADDYFILE_BYTES + 1);
        assert!(matches!(
            validate(&cfg, &big).await,
            Err(Error::PayloadTooLarge(_))
        ));
    }

    // --- Container-Modus mit einem Fake-Programm als "docker" ---------------------------

    /// Legt ein Skript an, das jeden Aufruf (ein Argument je Zeile, `--` am Ende)
    /// und stdin von `adapt` protokolliert. Der Aufruf `inspect` meldet `true`.
    /// `BAD` im Text macht `adapt` ungültig; die Datei `fail-reload` lässt genau
    /// ein `reload` scheitern; `down` lässt `inspect` `false` melden.
    fn fake_runtime(dir: &Path) -> PathBuf {
        let bin = dir.join("docker");
        let script = format!(
            r#"#!/bin/sh
D='{d}'
for a in "$@"; do printf '%s\n' "$a"; done >> "$D/calls.log"
echo -- >> "$D/calls.log"
case "$1" in
  inspect)
    if [ -e "$D/down" ]; then echo false; else echo true; fi ;;
  exec)
    case "$*" in
      *" version") echo "v2.11.7 h1:abc=" ;;
      *" adapt "*) cat > "$D/stdin.copy"
        if grep -q BAD "$D/stdin.copy"; then echo "syntax error: BAD" >&2; exit 1; fi
        echo '{{"apps":{{"secret":"JSON-DUMP"}}}}'
        echo '{{"level":"warn","msg":"Caddyfile input is not formatted"}}' >&2
        echo "Valid configuration" >&2 ;;
      *" reload "*)
        if [ -e "$D/fail-reload" ]; then rm "$D/fail-reload"; echo "reload boom" >&2; exit 1; fi ;;
      *" infra") echo "daemon down" >&2; exit 125 ;;
    esac ;;
esac
"#,
            d = dir.display()
        );
        std::fs::write(&bin, script).unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        bin
    }

    fn container_cfg(dir: &Path, caddyfile: &Path) -> Config {
        let mut cfg = Config::default();
        cfg.caddy.container = Some("proxy-caddy-1".into());
        cfg.caddy.container_runtime = Some(fake_runtime(dir).to_string_lossy().into_owned());
        cfg.caddy.caddyfile_path = caddyfile.to_path_buf();
        cfg.caddy.write_mode = WriteMode::InPlace;
        cfg.validate().unwrap();
        cfg
    }

    fn calls(dir: &Path) -> Vec<Vec<String>> {
        let text = std::fs::read_to_string(dir.join("calls.log")).unwrap_or_default();
        text.split("--\n")
            .filter(|c| !c.is_empty())
            .map(|c| c.lines().map(str::to_string).collect())
            .collect()
    }

    use std::os::unix::fs::{MetadataExt, PermissionsExt};

    #[test]
    fn container_argument_arrays() {
        assert_eq!(
            exec_args("c", false, &["caddy", "version"]),
            ["exec", "c", "caddy", "version"]
        );
        let mut v = exec_args("c", true, &validate_tail());
        v.push("--validate".into());
        assert_eq!(
            v,
            [
                "exec",
                "-i",
                "c",
                "caddy",
                "adapt",
                "--config",
                "/dev/stdin",
                "--adapter",
                "caddyfile",
                "--validate"
            ]
        );
        assert_eq!(
            inspect_args("c"),
            ["inspect", "--format", "{{.State.Running}}", "c"]
        );
        assert_eq!(
            reload_tail("/etc/caddy/Caddyfile"),
            [
                "caddy",
                "reload",
                "--config",
                "/etc/caddy/Caddyfile",
                "--adapter",
                "caddyfile"
            ]
        );
    }

    #[tokio::test]
    async fn container_status_and_validate() {
        let d = tempfile::tempdir().unwrap();
        let cfg = container_cfg(d.path(), &d.path().join("Caddyfile"));
        let st = status(&cfg, &Policy::new(&cfg).unwrap()).await.unwrap();
        assert!(st.installed);
        assert_eq!(st.version.as_deref(), Some("v2.11.7"));
        assert!(st.service_state.is_none());

        let text = "a.test {\n\trespond \"$(id)\"\n}\n";
        let v = validate(&cfg, text).await.unwrap();
        assert!(v.valid);
        assert!(v.output.contains("Valid configuration"));
        assert!(!v.output.contains("JSON-DUMP"));
        assert_eq!(v.warnings.len(), 1);
        // Der Text kam unverändert über stdin.
        assert_eq!(
            std::fs::read_to_string(d.path().join("stdin.copy")).unwrap(),
            text
        );
        let all = calls(d.path());
        assert_eq!(all[0][0], "inspect");
        assert_eq!(
            all.last().unwrap(),
            &[
                "exec",
                "-i",
                "proxy-caddy-1",
                "caddy",
                "adapt",
                "--config",
                "/dev/stdin",
                "--adapter",
                "caddyfile",
                "--validate"
            ]
        );

        let bad = validate(&cfg, "BAD {").await.unwrap();
        assert!(!bad.valid);
        assert!(bad.output.contains("syntax error: BAD"));

        // Container gestoppt.
        std::fs::write(d.path().join("down"), "").unwrap();
        let st = status(&cfg, &Policy::new(&cfg).unwrap()).await.unwrap();
        assert!(!st.installed && st.version.is_none());
        assert!(matches!(
            validate(&cfg, text).await,
            Err(Error::CommandFailed { .. })
        ));
    }

    #[tokio::test]
    async fn container_runtime_errors_are_not_validation_results() {
        let d = tempfile::tempdir().unwrap();
        let cfg = container_cfg(d.path(), &d.path().join("Caddyfile"));
        let out = runtime_cmd(
            cfg.caddy.container_runtime.as_deref().unwrap(),
            Duration::from_secs(5),
        )
        .args(exec_args("c", false, &["infra"]))
        .run()
        .await
        .unwrap();
        assert_eq!(out.status, Some(125));
        assert!(check_exec_infra(&out, "x").is_err());
        // Eine fehlende Laufzeit meldet Unsupported.
        let mut missing = cfg.clone();
        missing.caddy.container_runtime = Some("/nonexistent/docker".into());
        assert!(matches!(
            validate(&missing, "a.test {\n}\n").await,
            Err(Error::Unsupported(_))
        ));
    }

    #[tokio::test]
    async fn container_apply_writes_in_place_and_reloads() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("Caddyfile");
        let old = "old.test {\n}\n";
        std::fs::write(&path, old).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o640)).unwrap();
        let before = std::fs::metadata(&path).unwrap();
        let cfg = container_cfg(d.path(), &path);

        let new = "new.test {\n}\n";
        let res = apply(&cfg, new.into(), Some(Sha256Hex::digest(old)))
            .await
            .unwrap();
        assert!(res.validation.valid);
        let after = std::fs::metadata(&path).unwrap();
        assert_eq!(after.ino(), before.ino());
        assert_eq!(after.mode() & 0o7777, 0o640);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), new);
        let last = calls(d.path()).pop().unwrap();
        assert_eq!(
            last,
            [
                "exec",
                "proxy-caddy-1",
                "caddy",
                "reload",
                "--config",
                "/etc/caddy/Caddyfile",
                "--adapter",
                "caddyfile"
            ]
        );

        // Reload scheitert: alter Inhalt kommt zurück, Inode bleibt, es wird erneut geladen.
        std::fs::write(d.path().join("fail-reload"), "").unwrap();
        let before_reloads = calls(d.path())
            .iter()
            .filter(|c| c.iter().any(|a| a == "reload"))
            .count();
        let err = apply(
            &cfg,
            "third.test {\n}\n".into(),
            Some(Sha256Hex::digest(new)),
        )
        .await
        .unwrap_err();
        assert!(matches!(err, Error::CommandFailed { .. }));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), new);
        assert_eq!(std::fs::metadata(&path).unwrap().ino(), before.ino());
        let reloads = calls(d.path())
            .iter()
            .filter(|c| c.iter().any(|a| a == "reload"))
            .count();
        assert_eq!(reloads - before_reloads, 2);

        // Ungültig: Datei bleibt unberührt, kein Reload.
        let err = apply(&cfg, "BAD".into(), Some(Sha256Hex::digest(new)))
            .await
            .unwrap_err();
        assert!(matches!(err, Error::Validation { .. }));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), new);
    }
}
