//! Config-Drift: Hashes und Inhalte von Dateien aus der Allowlist.

use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};

use opspulse_shared::model::drift::{
    FileBody, FileContent, FileHashOutcome, FileHashResult, MAX_FILE_CONTENT_BYTES, MAX_HASH_PATHS,
};
use opspulse_shared::names::{AbsolutePath, Sha256Hex};

use crate::config::Policy;
use crate::error::{Error, Result};
use crate::fsio;

enum Opened {
    File(std::fs::File, std::fs::Metadata),
    Missing,
    NotAllowed,
    NotRegular,
    Failed(String),
}

/// Öffnet einen Pfad aus der Allowlist. Der Pfad muss zur Allowlist passen
/// und, falls Verzeichnisse auf dem Weg Symlinks sind, muss auch das
/// tatsächliche Ziel dazu passen.
fn open_allowed(policy: &Policy, path: &Path) -> Opened {
    if !policy.drift_allowed(path) {
        return Opened::NotAllowed;
    }
    let file = match fsio::open_nofollow(path) {
        Ok(f) => f,
        Err(e) => {
            return match e.raw_os_error() {
                Some(libc::ENOENT) => Opened::Missing,
                // Symlink als letzter Teil, Socket oder Gerät ohne Prozess dahinter.
                Some(libc::ELOOP | libc::ENXIO) => Opened::NotRegular,
                _ => Opened::Failed(e.to_string()),
            };
        }
    };
    let resolved = std::fs::read_link(format!("/proc/self/fd/{}", file.as_raw_fd()));
    if let Ok(real) = resolved {
        if real != path && !policy.drift_allowed(&real) {
            return Opened::NotAllowed;
        }
    }
    match file.metadata() {
        Ok(m) if m.is_file() => Opened::File(file, m),
        Ok(_) => Opened::NotRegular,
        Err(e) => Opened::Failed(e.to_string()),
    }
}

pub fn hash_one(policy: &Policy, path: &Path, max_hash_bytes: u64) -> FileHashOutcome {
    match open_allowed(policy, path) {
        Opened::Missing => FileHashOutcome::Missing,
        Opened::NotAllowed => FileHashOutcome::NotAllowed,
        Opened::NotRegular => FileHashOutcome::NotRegularFile,
        Opened::Failed(message) => FileHashOutcome::Error { message },
        Opened::File(mut file, meta) => match fsio::hash_file(&mut file, max_hash_bytes) {
            Ok(sha256) => FileHashOutcome::Present {
                sha256,
                metadata: fsio::file_metadata(&file, &meta),
            },
            Err(e) => FileHashOutcome::Error {
                message: e.to_string(),
            },
        },
    }
}

pub async fn hash_files(
    policy: std::sync::Arc<Policy>,
    paths: Vec<AbsolutePath>,
    max_hash_bytes: u64,
) -> Result<Vec<FileHashResult>> {
    if paths.is_empty() || paths.len() > MAX_HASH_PATHS {
        return Err(Error::invalid(format!(
            "paths must contain between 1 and {MAX_HASH_PATHS} entries"
        )));
    }
    tokio::task::spawn_blocking(move || {
        paths
            .into_iter()
            .map(|p| FileHashResult {
                outcome: hash_one(&policy, &PathBuf::from(p.as_str()), max_hash_bytes),
                path: p,
            })
            .collect()
    })
    .await
    .map_err(|e| Error::internal(format!("hash task failed: {e}")))
}

pub async fn read_file(
    policy: std::sync::Arc<Policy>,
    path: AbsolutePath,
    max_bytes: u32,
    max_hash_bytes: u64,
) -> Result<FileContent> {
    if max_bytes == 0 || max_bytes > MAX_FILE_CONTENT_BYTES {
        return Err(Error::invalid(format!(
            "max_bytes must be between 1 and {MAX_FILE_CONTENT_BYTES}"
        )));
    }
    tokio::task::spawn_blocking(move || {
        let p = PathBuf::from(path.as_str());
        let (mut file, meta) = match open_allowed(&policy, &p) {
            Opened::File(f, m) => (f, m),
            Opened::NotAllowed => {
                return Err(Error::forbidden(format!(
                    "{path} is not on the drift path allowlist of this agent"
                )));
            }
            Opened::Missing => return Err(Error::not_found(format!("{path} does not exist"))),
            Opened::NotRegular => {
                return Err(Error::invalid(format!("{path} is not a regular file")));
            }
            Opened::Failed(m) => return Err(Error::internal(format!("cannot open {path}: {m}"))),
        };
        let metadata = fsio::file_metadata(&file, &meta);
        if meta.len() > u64::from(max_bytes) {
            let sha256 = fsio::hash_file(&mut file, max_hash_bytes)?;
            return Ok(FileContent {
                path,
                sha256,
                metadata,
                body: FileBody::TooLarge,
            });
        }
        let mut bytes = Vec::new();
        std::io::Read::read_to_end(
            &mut std::io::Read::take(&mut file, u64::from(max_bytes) + 1),
            &mut bytes,
        )?;
        if bytes.len() > max_bytes as usize {
            // Die Datei ist während des Lesens gewachsen.
            let mut again = fsio::open_nofollow(&p)?;
            let sha256 = fsio::hash_file(&mut again, max_hash_bytes)?;
            return Ok(FileContent {
                path,
                sha256,
                metadata,
                body: FileBody::TooLarge,
            });
        }
        let sha256 = Sha256Hex::digest(&bytes);
        let body = if bytes.contains(&0) {
            FileBody::Binary
        } else {
            match String::from_utf8(bytes) {
                Ok(text) => FileBody::Text(text),
                Err(_) => FileBody::Binary,
            }
        };
        Ok(FileContent {
            path,
            sha256,
            metadata,
            body,
        })
    })
    .await
    .map_err(|e| Error::internal(format!("read task failed: {e}")))?
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use std::sync::Arc;

    fn policy_for(dir: &Path) -> Arc<Policy> {
        let cfg = Config {
            drift_paths: vec![format!("{}/**", dir.display())],
            ..Config::default()
        };
        Arc::new(Policy::new(&cfg).unwrap())
    }

    fn abs(p: &Path) -> AbsolutePath {
        AbsolutePath::parse(p.to_string_lossy().into_owned()).unwrap()
    }

    #[tokio::test]
    async fn hash_outcomes_are_per_path() {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path().canonicalize().unwrap();
        std::fs::write(dir.join("a.conf"), "abc").unwrap();
        std::fs::create_dir(dir.join("sub")).unwrap();
        std::os::unix::fs::symlink(dir.join("a.conf"), dir.join("link")).unwrap();
        let policy = policy_for(&dir);
        let res = hash_files(
            policy,
            vec![
                abs(&dir.join("a.conf")),
                abs(&dir.join("missing")),
                abs(&dir.join("sub")),
                abs(&dir.join("link")),
                AbsolutePath::parse("/etc/shadow").unwrap(),
            ],
            1024,
        )
        .await
        .unwrap();
        match &res[0].outcome {
            FileHashOutcome::Present { sha256, metadata } => {
                assert_eq!(
                    sha256.as_str(),
                    "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
                );
                assert_eq!(metadata.size_bytes, 3);
                assert_eq!(metadata.mode & 0o600, 0o600);
            }
            other => panic!("unexpected {other:?}"),
        }
        assert_eq!(res[1].outcome, FileHashOutcome::Missing);
        assert_eq!(res[2].outcome, FileHashOutcome::NotRegularFile);
        assert_eq!(res[3].outcome, FileHashOutcome::NotRegularFile);
        assert_eq!(res[4].outcome, FileHashOutcome::NotAllowed);
    }

    #[tokio::test]
    async fn too_many_paths_are_rejected() {
        let d = tempfile::tempdir().unwrap();
        let policy = policy_for(d.path());
        let paths = vec![AbsolutePath::parse("/etc/hostname").unwrap(); MAX_HASH_PATHS + 1];
        assert!(matches!(
            hash_files(policy.clone(), paths, 10).await,
            Err(Error::InvalidRequest(_))
        ));
        assert!(hash_files(policy, vec![], 10).await.is_err());
    }

    #[tokio::test]
    async fn read_text_binary_and_too_large() {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path().canonicalize().unwrap();
        std::fs::write(dir.join("t"), "hello ä").unwrap();
        std::fs::write(dir.join("b"), [0u8, 1, 2]).unwrap();
        std::fs::write(dir.join("bad"), [0xffu8, 0xfe]).unwrap();
        std::fs::write(dir.join("big"), vec![b'x'; 100]).unwrap();
        let policy = policy_for(&dir);

        let t = read_file(policy.clone(), abs(&dir.join("t")), 1000, 1 << 20)
            .await
            .unwrap();
        assert_eq!(t.body, FileBody::Text("hello ä".into()));
        assert_eq!(t.sha256, Sha256Hex::digest("hello ä"));
        let b = read_file(policy.clone(), abs(&dir.join("b")), 1000, 1 << 20)
            .await
            .unwrap();
        assert_eq!(b.body, FileBody::Binary);
        let bad = read_file(policy.clone(), abs(&dir.join("bad")), 1000, 1 << 20)
            .await
            .unwrap();
        assert_eq!(bad.body, FileBody::Binary);
        let big = read_file(policy.clone(), abs(&dir.join("big")), 10, 1 << 20)
            .await
            .unwrap();
        assert_eq!(big.body, FileBody::TooLarge);
        assert_eq!(big.sha256, Sha256Hex::digest(vec![b'x'; 100]));

        assert!(matches!(
            read_file(policy.clone(), abs(&dir.join("t")), 0, 10).await,
            Err(Error::InvalidRequest(_))
        ));
        assert!(matches!(
            read_file(
                policy.clone(),
                abs(&dir.join("t")),
                MAX_FILE_CONTENT_BYTES + 1,
                10
            )
            .await,
            Err(Error::InvalidRequest(_))
        ));
        assert!(matches!(
            read_file(policy.clone(), abs(&dir.join("nope")), 10, 10).await,
            Err(Error::NotFound(_))
        ));
        assert!(matches!(
            read_file(policy, AbsolutePath::parse("/etc/passwd").unwrap(), 10, 10).await,
            Err(Error::Forbidden(_))
        ));
    }

    #[tokio::test]
    async fn symlinked_directory_must_stay_inside_the_allowlist() {
        let allowed = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let a = allowed.path().canonicalize().unwrap();
        let o = outside.path().canonicalize().unwrap();
        std::fs::write(o.join("secret"), "s").unwrap();
        std::os::unix::fs::symlink(&o, a.join("dir")).unwrap();
        let policy = policy_for(&a);
        let res = hash_files(policy, vec![abs(&a.join("dir/secret"))], 100)
            .await
            .unwrap();
        assert_eq!(res[0].outcome, FileHashOutcome::NotAllowed);
    }
}
