//! Quadlet-Dateien: auflisten, lesen, schreiben, löschen.
//!
//! System-Scope: `/etc/containers/systemd/`. User-Scope:
//! `~<user>/.config/containers/systemd/`. Im User-Scope laufen alle
//! Dateizugriffe mit den Rechten des Benutzers (`setfsuid`), damit ein
//! untergeschobener Symlink dem Agent keinen root-Schreibzugriff verschafft.

use std::collections::HashMap;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use opspulse_shared::model::quadlet::{
    MAX_QUADLET_BYTES, QuadletEntry, QuadletFile, QuadletWriteResult,
};
use opspulse_shared::names::{QuadletFileName, Scope, Sha256Hex};

use crate::config::{Config, Policy};
use crate::error::{Error, Result};
use crate::exec::{Cmd, Output, is_executable, truncate_utf8};
use crate::fsio::{self, Identity, WriteOpts};
use crate::{selinux, systemd};

pub const SYSTEM_DIR: &str = "/etc/containers/systemd";
const GENERATOR_CANDIDATES: [&str; 2] = ["/usr/libexec/podman/quadlet", "/usr/lib/podman/quadlet"];
const MAX_GENERATOR_OUTPUT: usize = 64 * 1024;

struct Target {
    scope: Scope,
    dir: PathBuf,
    identity: Option<Identity>,
}

fn target(policy: &Policy, scope: &Scope) -> Result<Target> {
    match scope {
        Scope::System => Ok(Target {
            scope: Scope::System,
            dir: PathBuf::from(SYSTEM_DIR),
            identity: None,
        }),
        Scope::User { user } => {
            let id = policy.resolve_user(user)?;
            Ok(Target {
                scope: scope.clone(),
                dir: id.home.join(".config/containers/systemd"),
                identity: Some(id),
            })
        }
    }
}

async fn blocking<T: Send + 'static>(
    id: Option<Identity>,
    f: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    tokio::task::spawn_blocking(move || match id {
        Some(id) => fsio::as_user(&id, f).and_then(|r| r),
        None => f(),
    })
    .await
    .map_err(|e| Error::internal(format!("file task failed: {e}")))?
}

/// `ServiceName=` aus einer Quadlet-Datei (beliebige Sektion; der erste Treffer gilt).
pub fn parse_service_name(content: &str) -> Option<String> {
    content.lines().find_map(|l| {
        let l = l.trim();
        let v = l
            .strip_prefix("ServiceName")?
            .trim_start()
            .strip_prefix('=')?;
        let v = v.trim();
        (!v.is_empty()).then(|| v.to_string())
    })
}

/// Name des erzeugten Services: `ServiceName=` hat Vorrang vor der Vorgabe.
pub fn service_name(name: &QuadletFileName, content: &str) -> String {
    match parse_service_name(content) {
        Some(n) if n.ends_with(".service") => n,
        Some(n) => format!("{n}.service"),
        None => name.default_service_name().to_string(),
    }
}

fn entry_for(
    scope: &Scope,
    name: QuadletFileName,
    path: &Path,
    content: &[u8],
    meta: &std::fs::Metadata,
) -> QuadletEntry {
    let text = String::from_utf8_lossy(content);
    QuadletEntry {
        scope: scope.clone(),
        kind: name.kind(),
        path: path.display().to_string(),
        size_bytes: meta.len(),
        sha256: Sha256Hex::digest(content),
        modified_at: fsio::mtime_of(meta),
        service_name: service_name(&name, &text),
        service_state: None,
        name,
    }
}

fn check_owner(id: &Option<Identity>, meta: &std::fs::Metadata, path: &Path) -> Result<()> {
    match id {
        Some(id) if meta.uid() != id.uid => Err(Error::forbidden(format!(
            "{} is not owned by user `{}`",
            path.display(),
            id.name
        ))),
        _ => Ok(()),
    }
}

fn read_entry(t: &Target, name: &QuadletFileName) -> Result<Option<(QuadletEntry, Vec<u8>)>> {
    let path = t.dir.join(name.as_str());
    let Some((bytes, meta)) = fsio::read_regular(&path, MAX_QUADLET_BYTES)? else {
        return Ok(None);
    };
    check_owner(&t.identity, &meta, &path)?;
    let entry = entry_for(&t.scope, name.clone(), &path, &bytes, &meta);
    Ok(Some((entry, bytes)))
}

pub async fn list(cfg: &Config, policy: &Policy, scope: &Scope) -> Result<Vec<QuadletEntry>> {
    let t = target(policy, scope)?;
    let id = t.identity.clone();
    let mut entries = blocking(id, move || {
        let rd = match std::fs::read_dir(&t.dir) {
            Ok(rd) => rd,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(e.into()),
        };
        let mut out = Vec::new();
        for item in rd.flatten() {
            let Ok(name) = QuadletFileName::parse(item.file_name().to_string_lossy().into_owned())
            else {
                continue;
            };
            match read_entry(&t, &name) {
                Ok(Some((entry, _))) => out.push(entry),
                Ok(None) => {}
                // Symlinks, fremde Eigentümer, zu große Dateien: auslassen, nicht abbrechen.
                Err(e) => tracing::debug!(file = %name, error = %e, "skipping quadlet file"),
            }
        }
        Ok(out)
    })
    .await?;
    entries.sort_by(|a, b| a.name.cmp(&b.name));

    let names: Vec<String> = entries.iter().map(|e| e.service_name.clone()).collect();
    if !names.is_empty() {
        if let Ok(summaries) = systemd::summaries_for(cfg, policy, scope, &names, &[]).await {
            let states: HashMap<_, _> = summaries
                .into_iter()
                .filter(|s| s.load_state != "not-found")
                .map(|s| (s.name, s.active_state))
                .collect();
            for e in &mut entries {
                e.service_state = states.get(&e.service_name).copied();
            }
        }
    }
    Ok(entries)
}

pub async fn read(policy: &Policy, scope: &Scope, name: QuadletFileName) -> Result<QuadletFile> {
    let t = target(policy, scope)?;
    let id = t.identity.clone();
    blocking(id, move || {
        let (entry, bytes) = read_entry(&t, &name)?
            .ok_or_else(|| Error::not_found(format!("quadlet file {name} does not exist")))?;
        let content = String::from_utf8(bytes)
            .map_err(|_| Error::invalid(format!("{name} is not valid UTF-8")))?;
        Ok(QuadletFile { entry, content })
    })
    .await
}

/// Findet den Quadlet-Generator der installierten Podman-Version.
fn generator_path() -> Option<PathBuf> {
    GENERATOR_CANDIDATES
        .iter()
        .map(PathBuf::from)
        .find(|p| is_executable(p))
}

/// Meldet der Generator einen Fehler zu genau dieser Datei? Heuristik auf
/// stderr: Zeilen, die den Dateinamen nennen und nach Fehler aussehen.
pub fn generator_rejects(name: &str, stderr: &str) -> bool {
    const MARKERS: [&str; 8] = [
        "error",
        "converting",
        "unsupported",
        "invalid",
        "failed",
        "missing",
        "requires",
        "must",
    ];
    stderr.lines().any(|l| {
        let low = l.to_ascii_lowercase();
        l.contains(name)
            && !low.contains("loading source unit file")
            && MARKERS.iter().any(|m| low.contains(m))
    })
}

struct GeneratorRun {
    ok: bool,
    stderr: String,
    text: String,
}

async fn run_generator(cfg: &Config, t: &Target) -> Option<GeneratorRun> {
    let bin = generator_path()?;
    let mut cmd = Cmd::new(bin.to_string_lossy(), cfg.limits.command_timeout())
        .arg("-dryrun")
        .max_output(4 * MAX_GENERATOR_OUTPUT);
    if let Some(id) = &t.identity {
        // Der Generator liest im User-Modus das Home des *aktuellen* Benutzers.
        cmd = cmd
            .arg("-user")
            .run_as(id.uid, id.gid)
            .env("HOME", id.home.to_string_lossy())
            .env("XDG_CONFIG_HOME", id.home.join(".config").to_string_lossy())
            .env("XDG_RUNTIME_DIR", format!("/run/user/{}", id.uid))
            .cwd("/");
    }
    let out: Output = match cmd.run().await {
        Ok(o) => o,
        Err(e) => {
            return Some(GeneratorRun {
                ok: true,
                stderr: String::new(),
                text: format!("quadlet generator could not be run: {e}"),
            });
        }
    };
    let mut text = out.stderr_text();
    let stdout = out.stdout_text();
    if !stdout.is_empty() {
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        text.push_str(&stdout);
    }
    truncate_utf8(&mut text, MAX_GENERATOR_OUTPUT);
    Some(GeneratorRun {
        ok: out.success(),
        stderr: out.stderr_text(),
        text,
    })
}

struct Previous {
    bytes: Option<Vec<u8>>,
    sha: Option<Sha256Hex>,
}

pub async fn write(
    cfg: &Config,
    policy: &Policy,
    scope: &Scope,
    name: QuadletFileName,
    content: String,
    expected: Option<Sha256Hex>,
    daemon_reload: bool,
) -> Result<QuadletWriteResult> {
    if content.len() > MAX_QUADLET_BYTES {
        return Err(Error::PayloadTooLarge(format!(
            "quadlet content exceeds {MAX_QUADLET_BYTES} bytes"
        )));
    }
    if content.contains('\0') {
        return Err(Error::invalid("quadlet content must not contain NUL bytes"));
    }
    let t = target(policy, scope)?;
    let path = t.dir.join(name.as_str());
    let new_sha = Sha256Hex::digest(content.as_bytes());

    let write_t = Target {
        scope: t.scope.clone(),
        dir: t.dir.clone(),
        identity: t.identity.clone(),
    };
    let wname = name.clone();
    let wcontent = content.clone();
    let prev = blocking(t.identity.clone(), move || {
        std::fs::create_dir_all(&write_t.dir)?;
        let existing = read_entry(&write_t, &wname)?;
        match (&expected, &existing) {
            (None, Some(_)) => {
                return Err(Error::conflict(format!(
                    "{wname} already exists; pass its current sha256 to overwrite it"
                )));
            }
            (Some(_), None) => {
                return Err(Error::not_found(format!(
                    "quadlet file {wname} does not exist"
                )));
            }
            (Some(exp), Some((entry, _))) if *exp != entry.sha256 => {
                return Err(Error::conflict(format!(
                    "{wname} was modified since it was read (expected {exp}, found {})",
                    entry.sha256
                )));
            }
            _ => {}
        }
        let target_path = write_t.dir.join(wname.as_str());
        fsio::atomic_write(
            &target_path,
            wcontent.as_bytes(),
            WriteOpts {
                mode: Some(0o644),
                // System-Quadlets gehören root; im User-Scope gehört die Datei dem Ersteller.
                owner: write_t.identity.is_none().then_some((0, 0)),
            },
        )?;
        Ok(match existing {
            Some((entry, bytes)) => Previous {
                bytes: Some(bytes),
                sha: Some(entry.sha256),
            },
            None => Previous {
                bytes: None,
                sha: None,
            },
        })
    })
    .await?;
    selinux::restorecon(cfg, &path).await;

    let mut generator_output = String::new();
    match run_generator(cfg, &t).await {
        None => generator_output
            .push_str("quadlet generator not found on this host; file was not checked"),
        Some(run) => {
            if !run.ok && generator_rejects(name.as_str(), &run.stderr) {
                // Datei zurückrollen, damit kein defektes Quadlet liegen bleibt.
                let restored = rollback(cfg, &t, &name, &prev).await;
                return Err(Error::validation(
                    format!(
                        "the quadlet generator rejected {name}; {}",
                        if restored {
                            "the previous state was restored"
                        } else {
                            "restoring the previous state failed"
                        }
                    ),
                    serde_json::json!({ "output": run.text, "restored": restored }),
                ));
            }
            generator_output = run.text;
        }
    }

    let mut daemon_reloaded = false;
    if daemon_reload {
        match systemd::daemon_reload(cfg, policy, scope).await {
            Ok(()) => daemon_reloaded = true,
            Err(e) => {
                if !generator_output.is_empty() {
                    generator_output.push('\n');
                }
                generator_output.push_str(&format!("daemon-reload failed: {e}"));
            }
        }
    }
    Ok(QuadletWriteResult {
        path: path.display().to_string(),
        previous_sha256: prev.sha,
        sha256: new_sha,
        daemon_reloaded,
        generator_output,
    })
}

async fn rollback(cfg: &Config, t: &Target, name: &QuadletFileName, prev: &Previous) -> bool {
    let path = t.dir.join(name.as_str());
    let old = prev.bytes.clone();
    let p = path.clone();
    let owner = t.identity.is_none().then_some((0, 0));
    let result = blocking(t.identity.clone(), move || match old {
        Some(bytes) => fsio::atomic_write(
            &p,
            &bytes,
            WriteOpts {
                mode: Some(0o644),
                owner,
            },
        ),
        None => std::fs::remove_file(&p).map_err(Error::from),
    })
    .await;
    if prev.bytes.is_some() {
        selinux::restorecon(cfg, &path).await;
    }
    match result {
        Ok(()) => true,
        Err(e) => {
            tracing::error!(file = %name, error = %e, "rolling back quadlet failed");
            false
        }
    }
}

pub async fn delete(
    cfg: &Config,
    policy: &Policy,
    scope: &Scope,
    name: QuadletFileName,
    expected: Sha256Hex,
    daemon_reload: bool,
) -> Result<()> {
    let t = target(policy, scope)?;
    let dt = Target {
        scope: t.scope.clone(),
        dir: t.dir.clone(),
        identity: t.identity.clone(),
    };
    blocking(t.identity.clone(), move || {
        let (entry, _) = read_entry(&dt, &name)?
            .ok_or_else(|| Error::not_found(format!("quadlet file {name} does not exist")))?;
        if entry.sha256 != expected {
            return Err(Error::conflict(format!(
                "{name} was modified since it was read (expected {expected}, found {})",
                entry.sha256
            )));
        }
        std::fs::remove_file(dt.dir.join(name.as_str()))?;
        Ok(())
    })
    .await?;
    if daemon_reload {
        systemd::daemon_reload(cfg, policy, scope)
            .await
            .map_err(|e| {
                Error::command_failed(
                    format!("the file was deleted, but daemon-reload failed: {e}"),
                    None,
                )
            })?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn service_names() {
        let n = QuadletFileName::parse("web.container").unwrap();
        assert_eq!(service_name(&n, "[Container]\nImage=x\n"), "web.service");
        assert_eq!(
            service_name(&n, "[Container]\nImage=x\nServiceName=custom\n"),
            "custom.service"
        );
        assert_eq!(
            service_name(
                &n,
                "[Unit]\n# ServiceName=ignored\n[Container]\nServiceName = other.service\n"
            ),
            "other.service"
        );
        let net = QuadletFileName::parse("backend.network").unwrap();
        assert_eq!(service_name(&net, ""), "backend-network.service");
        assert_eq!(parse_service_name("ServiceNameX=1\n"), None);
    }

    #[test]
    fn generator_error_heuristic() {
        let err = "quadlet-generator[88]: converting \"web.container\": unsupported key 'Foo' in group 'Container' in /etc/containers/systemd/web.container\n";
        assert!(generator_rejects("web.container", err));
        assert!(!generator_rejects("other.container", err));
        let ok = "quadlet-generator[88]: Loading source unit file /etc/containers/systemd/web.container\n";
        assert!(!generator_rejects("web.container", ok));
        assert!(!generator_rejects("web.container", ""));
    }

    fn fixture(dir: &Path) -> Target {
        Target {
            scope: Scope::System,
            dir: dir.to_path_buf(),
            identity: None,
        }
    }

    #[test]
    fn read_entry_reports_hash_and_service() {
        let d = tempfile::tempdir().unwrap();
        let body = "[Container]\nImage=docker.io/library/nginx\nServiceName=site\n";
        std::fs::write(d.path().join("web.container"), body).unwrap();
        let t = fixture(d.path());
        let name = QuadletFileName::parse("web.container").unwrap();
        let (entry, bytes) = read_entry(&t, &name).unwrap().unwrap();
        assert_eq!(bytes, body.as_bytes());
        assert_eq!(entry.sha256, Sha256Hex::digest(body));
        assert_eq!(entry.service_name, "site.service");
        assert_eq!(entry.size_bytes, body.len() as u64);
        assert!(entry.modified_at.is_some());
        let none = QuadletFileName::parse("none.container").unwrap();
        assert!(read_entry(&t, &none).unwrap().is_none());
    }

    #[test]
    fn symlinked_quadlet_is_refused() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("real"), "x").unwrap();
        std::os::unix::fs::symlink(d.path().join("real"), d.path().join("a.container")).unwrap();
        let name = QuadletFileName::parse("a.container").unwrap();
        assert!(matches!(
            read_entry(&fixture(d.path()), &name),
            Err(Error::Forbidden(_))
        ));
    }

    #[test]
    fn foreign_owner_is_refused_in_user_scope() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.container");
        std::fs::write(&p, "x").unwrap();
        let meta = std::fs::metadata(&p).unwrap();
        let other = Some(Identity {
            name: "someone".into(),
            uid: meta.uid() + 1,
            gid: 0,
            home: PathBuf::from("/nonexistent"),
        });
        assert!(check_owner(&other, &meta, &p).is_err());
        assert!(check_owner(&None, &meta, &p).is_ok());
    }

    #[tokio::test]
    async fn write_validates_input_before_touching_disk() {
        let cfg = Config::default();
        let policy = Policy::new(&cfg).unwrap();
        let name = QuadletFileName::parse("x.container").unwrap();
        let big = "a".repeat(MAX_QUADLET_BYTES + 1);
        assert!(matches!(
            write(
                &cfg,
                &policy,
                &Scope::System,
                name.clone(),
                big,
                None,
                false
            )
            .await,
            Err(Error::PayloadTooLarge(_))
        ));
        assert!(matches!(
            write(
                &cfg,
                &policy,
                &Scope::System,
                name,
                "a\0b".into(),
                None,
                false
            )
            .await,
            Err(Error::InvalidRequest(_))
        ));
        let user = Scope::User {
            user: opspulse_shared::names::LinuxUserName::parse("nobody").unwrap(),
        };
        assert!(matches!(
            list(&cfg, &policy, &user).await,
            Err(Error::Forbidden(_))
        ));
    }
}
