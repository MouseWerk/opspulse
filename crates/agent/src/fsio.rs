//! Dateizugriff: lesen ohne Symlinks zu folgen, atomar schreiben, Rechte
//! eines anderen Benutzers annehmen.
//!
//! Alle Funktionen hier blockieren und gehören in `spawn_blocking`.

use std::fs::{File, Metadata, OpenOptions, Permissions};
use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use nix::unistd::{Gid, Uid, setfsgid, setfsuid};
use opspulse_shared::model::drift::FileMetadata;
use opspulse_shared::names::Sha256Hex;
use sha2::{Digest, Sha256};

use crate::error::{Error, Result};

/// Aufgelöster Benutzer des User-Scopes.
#[derive(Debug, Clone)]
pub struct Identity {
    pub name: String,
    pub uid: u32,
    pub gid: u32,
    pub home: PathBuf,
}

/// Öffnet eine Datei zum Lesen. Ein Symlink als letzter Pfadteil wird
/// abgelehnt (`O_NOFOLLOW`), ein FIFO blockiert nicht (`O_NONBLOCK`).
pub fn open_nofollow(path: &Path) -> std::io::Result<File> {
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(path)
}

fn is_symlink_error(e: &std::io::Error) -> bool {
    e.raw_os_error() == Some(libc::ELOOP)
}

/// Öffnet eine reguläre Datei. `Ok(None)`, wenn sie nicht existiert.
pub fn open_regular(path: &Path) -> Result<Option<(File, Metadata)>> {
    match open_nofollow(path) {
        Ok(f) => {
            let meta = f.metadata()?;
            if !meta.is_file() {
                return Err(Error::invalid(format!(
                    "{} is not a regular file",
                    path.display()
                )));
            }
            Ok(Some((f, meta)))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) if is_symlink_error(&e) => Err(Error::forbidden(format!(
            "{} is a symbolic link; refusing to follow it",
            path.display()
        ))),
        Err(e) => Err(e.into()),
    }
}

/// Liest eine reguläre Datei vollständig. `Ok(None)`, wenn sie fehlt.
pub fn read_regular(path: &Path, max_bytes: usize) -> Result<Option<(Vec<u8>, Metadata)>> {
    let Some((file, meta)) = open_regular(path)? else {
        return Ok(None);
    };
    if meta.len() > max_bytes as u64 {
        return Err(Error::PayloadTooLarge(format!(
            "{} is larger than {max_bytes} bytes",
            path.display()
        )));
    }
    let mut buf = Vec::with_capacity(meta.len() as usize);
    file.take(max_bytes as u64 + 1).read_to_end(&mut buf)?;
    if buf.len() > max_bytes {
        return Err(Error::PayloadTooLarge(format!(
            "{} is larger than {max_bytes} bytes",
            path.display()
        )));
    }
    Ok(Some((buf, meta)))
}

/// Hash einer geöffneten Datei, höchstens `limit` Bytes.
pub fn hash_file(file: &mut File, limit: u64) -> Result<Sha256Hex> {
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    let mut total = 0u64;
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        total += n as u64;
        if total > limit {
            return Err(Error::PayloadTooLarge(format!(
                "file is larger than the hash limit of {limit} bytes"
            )));
        }
        hasher.update(&buf[..n]);
    }
    Sha256Hex::parse(hex::encode(hasher.finalize())).map_err(|e| Error::internal(e.to_string()))
}

pub fn mtime_of(meta: &Metadata) -> Option<DateTime<Utc>> {
    DateTime::from_timestamp(meta.mtime(), u32::try_from(meta.mtime_nsec()).unwrap_or(0))
}

/// Dateiattribute im Format des Protokolls.
pub fn file_metadata(file: &File, meta: &Metadata) -> FileMetadata {
    FileMetadata {
        size_bytes: meta.len(),
        modified_at: mtime_of(meta),
        mode: meta.mode() & 0o7777,
        uid: meta.uid(),
        gid: meta.gid(),
        selinux_context: selinux_context(file),
    }
}

/// SELinux-Kontext aus dem xattr `security.selinux`.
#[allow(unsafe_code)]
pub fn selinux_context(file: &File) -> Option<String> {
    let mut buf = [0u8; 512];
    // SAFETY: Der Deskriptor gehört zu `file` und bleibt während des Aufrufs
    // offen. `buf` ist für `buf.len()` Bytes beschreibbar, der Name ist
    // NUL-terminiert.
    let n = unsafe {
        libc::fgetxattr(
            file.as_raw_fd(),
            c"security.selinux".as_ptr(),
            buf.as_mut_ptr().cast(),
            buf.len(),
        )
    };
    let n = usize::try_from(n).ok().filter(|n| *n > 0)?;
    let raw = &buf[..n];
    let raw = raw.strip_suffix(&[0]).unwrap_or(raw);
    Some(String::from_utf8_lossy(raw).into_owned())
}

/// Optionen für [`atomic_write`].
#[derive(Debug, Default, Clone, Copy)]
pub struct WriteOpts {
    /// `None`: Modus der bestehenden Datei, sonst 0644.
    pub mode: Option<u32>,
    /// `None`: Eigentümer der bestehenden Datei, sonst der des Prozesses.
    pub owner: Option<(u32, u32)>,
}

/// Schreibt `data` atomar: Tempdatei im Zielverzeichnis, fsync, rename,
/// fsync des Verzeichnisses. Modus und Eigentümer einer bestehenden Datei
/// bleiben erhalten. Ein Symlink als Ziel wird abgelehnt.
pub fn atomic_write(path: &Path, data: &[u8], opts: WriteOpts) -> Result<()> {
    let dir = path
        .parent()
        .ok_or_else(|| Error::invalid("target path has no parent directory"))?;
    let name = path
        .file_name()
        .ok_or_else(|| Error::invalid("target path has no file name"))?
        .to_string_lossy();
    let existing = match std::fs::symlink_metadata(path) {
        Ok(m) if m.file_type().is_file() => Some(m),
        Ok(_) => {
            return Err(Error::invalid(format!(
                "{} exists but is not a regular file",
                path.display()
            )));
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(e.into()),
    };

    let mut tmp = tempfile::Builder::new()
        .prefix(&format!(".{name}.opspulse-"))
        .suffix(".tmp")
        .tempfile_in(dir)?;
    tmp.write_all(data)?;
    let mode = opts
        .mode
        .or_else(|| existing.as_ref().map(|m| m.mode() & 0o7777))
        .unwrap_or(0o644);
    tmp.as_file()
        .set_permissions(Permissions::from_mode(mode))?;
    let owner = opts
        .owner
        .or_else(|| existing.as_ref().map(|m| (m.uid(), m.gid())));
    if let Some((uid, gid)) = owner {
        std::os::unix::fs::fchown(tmp.as_file(), Some(uid), Some(gid))?;
    }
    tmp.as_file().sync_all()?;
    tmp.persist(path).map_err(|e| Error::from(e.error))?;
    File::open(dir)?.sync_all()?;
    Ok(())
}

/// Schreibt `data` in die bestehende Datei selbst: öffnen ohne Symlink zu
/// folgen, kürzen, schreiben, `fsync`. Inode, Modus und Eigentümer bleiben
/// erhalten; nur so sieht ein Container mit einzeln eingebundener Datei
/// (Bind-Mount am Inode) die neue Fassung. Nicht atomar: ein Abbruch mitten im
/// Schreiben hinterlässt eine unvollständige Datei. Existiert das Ziel nicht,
/// wird es wie bei [`atomic_write`] neu angelegt.
pub fn write_in_place(path: &Path, data: &[u8], opts: WriteOpts) -> Result<()> {
    match std::fs::symlink_metadata(path) {
        Ok(m) if m.file_type().is_file() => {}
        Ok(_) => {
            return Err(Error::invalid(format!(
                "{} exists but is not a regular file",
                path.display()
            )));
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return atomic_write(path, data, opts);
        }
        Err(e) => return Err(e.into()),
    }
    let mut file = OpenOptions::new()
        .write(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(path)
        .map_err(|e| {
            if is_symlink_error(&e) {
                Error::forbidden(format!(
                    "{} is a symbolic link; refusing to follow it",
                    path.display()
                ))
            } else {
                e.into()
            }
        })?;
    if !file.metadata()?.is_file() {
        return Err(Error::invalid(format!(
            "{} is not a regular file",
            path.display()
        )));
    }
    file.set_len(0)?;
    file.write_all(data)?;
    file.sync_all()?;
    Ok(())
}

/// Führt `f` mit Dateisystem-Rechten von `id` aus (`setfsuid`/`setfsgid`).
///
/// Damit kann ein Benutzer dem Agent keinen Symlink unterschieben, der
/// root-Schreibzugriff auf fremde Pfade erschleicht: alle Zugriffe laufen
/// mit den Rechten des Benutzers. Die Umstellung gilt nur für den
/// aufrufenden Thread, deshalb muss `f` im selben Thread bleiben.
pub fn as_user<T>(id: &Identity, f: impl FnOnce() -> T) -> Result<T> {
    struct Restore {
        uid: Uid,
        gid: Gid,
    }
    impl Drop for Restore {
        fn drop(&mut self) {
            // Erst die UID zurück, danach hat der Thread wieder die Rechte für die GID.
            setfsuid(self.uid);
            setfsgid(self.gid);
        }
    }
    let current = |uid: bool| -> u32 {
        // Eine ungültige ID ändert nichts und liefert den aktuellen Wert.
        if uid {
            setfsuid(Uid::from_raw(u32::MAX)).as_raw()
        } else {
            setfsgid(Gid::from_raw(u32::MAX)).as_raw()
        }
    };
    let restore = Restore {
        uid: Uid::from_raw(current(true)),
        gid: Gid::from_raw(current(false)),
    };
    setfsgid(Gid::from_raw(id.gid));
    setfsuid(Uid::from_raw(id.uid));
    // `setfsuid` meldet Fehler nur über den Rückgabewert der nächsten Abfrage.
    if current(true) != id.uid || current(false) != id.gid {
        return Err(Error::internal(format!(
            "cannot assume the file system identity of `{}`",
            id.name
        )));
    }
    let out = f();
    drop(restore);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn in_place_keeps_inode_mode_and_owner() {
        use std::os::unix::fs::MetadataExt;
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("Caddyfile");
        std::fs::write(&p, "long old content that is longer\n").unwrap();
        std::fs::set_permissions(&p, Permissions::from_mode(0o640)).unwrap();
        let before = std::fs::metadata(&p).unwrap();
        // Ein zweiter Verweis steht für den Bind-Mount: er hängt am Inode.
        let mount = d.path().join("mount");
        std::fs::hard_link(&p, &mount).unwrap();
        write_in_place(&p, b"new\n", WriteOpts::default()).unwrap();
        let after = std::fs::metadata(&p).unwrap();
        assert_eq!(before.ino(), after.ino());
        assert_eq!(after.mode() & 0o7777, 0o640);
        assert_eq!((before.uid(), before.gid()), (after.uid(), after.gid()));
        assert_eq!(std::fs::read_to_string(&mount).unwrap(), "new\n");
        // atomic_write dagegen ersetzt den Inode.
        atomic_write(&p, b"x\n", WriteOpts::default()).unwrap();
        assert_ne!(std::fs::metadata(&p).unwrap().ino(), before.ino());
        assert_eq!(std::fs::read_to_string(&mount).unwrap(), "new\n");
    }

    #[test]
    fn in_place_creates_missing_and_rejects_symlinks() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("new");
        write_in_place(&p, b"a", WriteOpts::default()).unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), b"a");
        let link = d.path().join("link");
        symlink(&p, &link).unwrap();
        assert!(write_in_place(&link, b"b", WriteOpts::default()).is_err());
        assert_eq!(std::fs::read(&p).unwrap(), b"a");
    }

    #[test]
    fn nofollow_rejects_symlinks() {
        let d = tempfile::tempdir().unwrap();
        let real = d.path().join("real");
        std::fs::write(&real, "x").unwrap();
        let link = d.path().join("link");
        symlink(&real, &link).unwrap();
        assert!(matches!(open_regular(&link), Err(Error::Forbidden(_))));
        assert!(open_regular(&real).unwrap().is_some());
        assert!(open_regular(&d.path().join("missing")).unwrap().is_none());
        assert!(matches!(
            open_regular(d.path()),
            Err(Error::InvalidRequest(_))
        ));
    }

    #[test]
    fn read_regular_enforces_limit() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("f");
        std::fs::write(&p, "hello").unwrap();
        assert_eq!(read_regular(&p, 5).unwrap().unwrap().0, b"hello");
        assert!(matches!(
            read_regular(&p, 4),
            Err(Error::PayloadTooLarge(_))
        ));
    }

    #[test]
    fn atomic_write_preserves_mode_and_leaves_no_temp() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("conf");
        std::fs::write(&p, "old").unwrap();
        std::fs::set_permissions(&p, Permissions::from_mode(0o600)).unwrap();
        atomic_write(&p, b"new", WriteOpts::default()).unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), b"new");
        assert_eq!(std::fs::metadata(&p).unwrap().mode() & 0o7777, 0o600);
        assert_eq!(std::fs::read_dir(d.path()).unwrap().count(), 1);

        let q = d.path().join("fresh");
        atomic_write(&q, b"a", WriteOpts::default()).unwrap();
        assert_eq!(std::fs::metadata(&q).unwrap().mode() & 0o7777, 0o644);
        atomic_write(
            &q,
            b"b",
            WriteOpts {
                mode: Some(0o640),
                owner: None,
            },
        )
        .unwrap();
        assert_eq!(std::fs::metadata(&q).unwrap().mode() & 0o7777, 0o640);
    }

    #[test]
    fn atomic_write_refuses_symlink_target() {
        let d = tempfile::tempdir().unwrap();
        let real = d.path().join("real");
        std::fs::write(&real, "x").unwrap();
        let link = d.path().join("link");
        symlink(&real, &link).unwrap();
        assert!(atomic_write(&link, b"evil", WriteOpts::default()).is_err());
        assert_eq!(std::fs::read(&real).unwrap(), b"x");
    }

    #[test]
    fn hash_limit() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("f");
        std::fs::write(&p, "abc").unwrap();
        let mut f = File::open(&p).unwrap();
        assert_eq!(
            hash_file(&mut f, 10).unwrap().as_str(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        let mut f = File::open(&p).unwrap();
        assert!(hash_file(&mut f, 2).is_err());
    }

    #[test]
    fn as_user_writes_with_the_users_identity() {
        if !Uid::effective().is_root() {
            return;
        }
        let d = tempfile::tempdir().unwrap();
        std::fs::set_permissions(d.path(), Permissions::from_mode(0o777)).unwrap();
        let id = Identity {
            name: "nobody".into(),
            uid: 65534,
            gid: 65534,
            home: d.path().to_path_buf(),
        };
        let target = d.path().join("owned-by-user");
        as_user(&id, || atomic_write(&target, b"x", WriteOpts::default()))
            .unwrap()
            .unwrap();
        assert_eq!(std::fs::metadata(&target).unwrap().uid(), 65534);
        // Im Thread gilt danach wieder root.
        let other = d.path().join("owned-by-root");
        std::fs::write(&other, "x").unwrap();
        assert_eq!(std::fs::metadata(&other).unwrap().uid(), 0);
        // Ein root-eigenes Verzeichnis ohne Schreibrecht für andere bleibt zu.
        let locked = tempfile::tempdir().unwrap();
        std::fs::set_permissions(locked.path(), Permissions::from_mode(0o755)).unwrap();
        let denied = as_user(&id, || std::fs::write(locked.path().join("x"), "y")).unwrap();
        assert!(denied.is_err());
    }
}
