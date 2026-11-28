//! Start externer Programme.
//!
//! Regeln: nur `tokio::process::Command` mit festem Argument-Array, nie eine
//! Shell. Die Umgebung wird geleert, gesetzt sind nur `PATH` und
//! `LANG=C.UTF-8`. Jeder Aufruf hat ein Timeout und eine Obergrenze für die
//! Ausgabe. Kindprozesse werden beim Abbruch der Anfrage beendet.

use std::ffi::OsString;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::process::{Child, Command};

/// Fester Suchpfad. Der PATH des Agents selbst spielt keine Rolle.
pub const SEARCH_PATH: &str = "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin";

/// Standardobergrenze für die Ausgabe eines Programms (1 MiB je Strom).
pub const DEFAULT_MAX_OUTPUT: usize = 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum ExecError {
    #[error("`{0}` is not installed on this host")]
    NotInstalled(String),
    #[error("failed to start `{program}`: {source}")]
    Spawn { program: String, source: io::Error },
    #[error("`{program}` did not finish within {secs}s and was killed")]
    Timeout { program: String, secs: u64 },
    #[error("i/o error while running `{program}`: {source}")]
    Io { program: String, source: io::Error },
}

/// Ist `path` eine ausführbare, reguläre Datei?
pub fn is_executable(path: &Path) -> bool {
    std::fs::metadata(path)
        .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

/// Sucht ein Programm im festen Suchpfad. Absolute Pfade werden nur geprüft.
pub fn which(name: &str) -> Option<PathBuf> {
    if name.contains('/') {
        let p = PathBuf::from(name);
        return is_executable(&p).then_some(p);
    }
    SEARCH_PATH
        .split(':')
        .map(|dir| Path::new(dir).join(name))
        .find(|p| is_executable(p))
}

/// Ergebnis eines beendeten Programms.
#[derive(Debug, Clone)]
pub struct Output {
    /// `None`, wenn der Prozess durch ein Signal endete.
    pub status: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    /// Ausgabe wurde an der Obergrenze abgeschnitten.
    pub truncated: bool,
}

impl Output {
    pub fn success(&self) -> bool {
        self.status == Some(0)
    }

    pub fn stdout_text(&self) -> String {
        String::from_utf8_lossy(&self.stdout).into_owned()
    }

    pub fn stderr_text(&self) -> String {
        String::from_utf8_lossy(&self.stderr).into_owned()
    }

    /// stdout gefolgt von stderr, wie ein Mensch es im Terminal sähe.
    pub fn combined_text(&self) -> String {
        let mut s = self.stdout_text();
        let e = self.stderr_text();
        if !s.is_empty() && !e.is_empty() && !s.ends_with('\n') {
            s.push('\n');
        }
        s.push_str(&e);
        s
    }
}

/// Beschreibung eines Aufrufs.
#[derive(Debug, Clone)]
pub struct Cmd {
    program: String,
    args: Vec<OsString>,
    timeout: Duration,
    max_output: usize,
    cwd: Option<PathBuf>,
    env: Vec<(String, String)>,
    ids: Option<(u32, u32)>,
    stdin: Option<Vec<u8>>,
}

impl Cmd {
    pub fn new(program: impl Into<String>, timeout: Duration) -> Self {
        Self {
            program: program.into(),
            args: Vec::new(),
            timeout,
            max_output: DEFAULT_MAX_OUTPUT,
            cwd: None,
            env: Vec::new(),
            ids: None,
            stdin: None,
        }
    }

    pub fn arg(mut self, a: impl Into<OsString>) -> Self {
        self.args.push(a.into());
        self
    }

    pub fn args<I, S>(mut self, a: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<OsString>,
    {
        self.args.extend(a.into_iter().map(Into::into));
        self
    }

    pub fn max_output(mut self, n: usize) -> Self {
        self.max_output = n;
        self
    }

    pub fn cwd(mut self, p: impl Into<PathBuf>) -> Self {
        self.cwd = Some(p.into());
        self
    }

    /// Zusätzliche Umgebungsvariable (die Umgebung ist sonst leer).
    pub fn env(mut self, k: impl Into<String>, v: impl Into<String>) -> Self {
        self.env.push((k.into(), v.into()));
        self
    }

    /// Daten, die auf stdin des Programms geschrieben werden (danach EOF).
    /// Ohne Aufruf ist stdin leer (`/dev/null`).
    pub fn stdin_bytes(mut self, data: impl Into<Vec<u8>>) -> Self {
        self.stdin = Some(data.into());
        self
    }

    /// Das Programm unter fremder UID/GID starten.
    pub fn run_as(mut self, uid: u32, gid: u32) -> Self {
        self.ids = Some((uid, gid));
        self
    }

    fn build(&self, path: &Path) -> Command {
        let mut c = Command::new(path);
        c.args(&self.args)
            .env_clear()
            .env("PATH", SEARCH_PATH)
            .env("LANG", "C.UTF-8")
            .stdin(Stdio::null())
            .kill_on_drop(true);
        for (k, v) in &self.env {
            c.env(k, v);
        }
        if let Some(d) = &self.cwd {
            c.current_dir(d);
        }
        if let Some((uid, gid)) = self.ids {
            c.uid(uid).gid(gid);
        }
        c
    }

    fn resolve(&self) -> Result<PathBuf, ExecError> {
        which(&self.program).ok_or_else(|| ExecError::NotInstalled(self.program.clone()))
    }

    /// Startet das Programm und wartet auf Ende, Timeout oder Abbruch.
    pub async fn run(mut self) -> Result<Output, ExecError> {
        let path = self.resolve()?;
        let mut cmd = self.build(&path);
        cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
        let input = self.stdin.take();
        if input.is_some() {
            cmd.stdin(Stdio::piped());
        }
        let mut child = cmd.spawn().map_err(|source| ExecError::Spawn {
            program: self.program.clone(),
            source,
        })?;
        let stdin_pipe = child.stdin.take();
        let (Some(so), Some(se)) = (child.stdout.take(), child.stderr.take()) else {
            return Err(ExecError::Io {
                program: self.program,
                source: io::Error::other("missing stdio pipe"),
            });
        };
        let max = self.max_output;
        let feed = async move {
            // Das Kind darf stdin vorzeitig schließen (EPIPE ist dann kein Fehler).
            if let (Some(mut pipe), Some(data)) = (stdin_pipe, input) {
                let _ = pipe.write_all(&data).await;
                let _ = pipe.shutdown().await;
            }
        };
        let work = async {
            let (o, e, ()) = tokio::join!(read_capped(so, max), read_capped(se, max), feed);
            let st = child.wait().await;
            (o, e, st)
        };
        match tokio::time::timeout(self.timeout, work).await {
            Ok((o, e, st)) => {
                let io_err = |source| ExecError::Io {
                    program: self.program.clone(),
                    source,
                };
                let (stdout, t1) = o.map_err(io_err)?;
                let (stderr, t2) = e.map_err(io_err)?;
                let st = st.map_err(io_err)?;
                Ok(Output {
                    status: st.code(),
                    stdout,
                    stderr,
                    truncated: t1 || t2,
                })
            }
            Err(_) => {
                let _ = child.start_kill();
                let _ = tokio::time::timeout(Duration::from_secs(2), child.wait()).await;
                Err(ExecError::Timeout {
                    program: self.program,
                    secs: self.timeout.as_secs(),
                })
            }
        }
    }

    /// Startet das Programm für einen Stream. stdout ist eine Pipe, stderr
    /// wird verworfen. `kill_on_drop` beendet den Prozess mit dem Handle.
    pub fn spawn_stream(self) -> Result<Child, ExecError> {
        let path = self.resolve()?;
        let mut cmd = self.build(&path);
        cmd.stdout(Stdio::piped()).stderr(Stdio::null());
        cmd.spawn().map_err(|source| ExecError::Spawn {
            program: self.program,
            source,
        })
    }
}

/// Liest bis EOF, behält aber höchstens `max` Bytes. Der Rest wird
/// verworfen, damit das Kind nie an einer vollen Pipe hängen bleibt.
async fn read_capped<R: AsyncRead + Unpin>(mut r: R, max: usize) -> io::Result<(Vec<u8>, bool)> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 8192];
    let mut truncated = false;
    loop {
        let n = r.read(&mut chunk).await?;
        if n == 0 {
            break;
        }
        let room = max.saturating_sub(buf.len());
        buf.extend_from_slice(&chunk[..n.min(room)]);
        if n > room {
            truncated = true;
        }
    }
    Ok((buf, truncated))
}

/// Ergebnis von [`read_line_capped`].
#[derive(Debug, PartialEq, Eq)]
pub enum LineRead {
    Eof,
    Line,
    /// Die Zeile war länger als die Obergrenze; `buf` enthält nur den Anfang.
    TooLong,
}

/// Liest eine Zeile (ohne `\n`) in `buf`, mit Obergrenze für den Speicher.
pub async fn read_line_capped<R: AsyncBufRead + Unpin>(
    r: &mut R,
    buf: &mut Vec<u8>,
    cap: usize,
) -> io::Result<LineRead> {
    buf.clear();
    let mut overflow = false;
    let mut any = false;
    loop {
        let avail = r.fill_buf().await?;
        if avail.is_empty() {
            return Ok(if !any {
                LineRead::Eof
            } else if overflow {
                LineRead::TooLong
            } else {
                LineRead::Line
            });
        }
        any = true;
        let (take, found) = match avail.iter().position(|&b| b == b'\n') {
            Some(p) => (p, true),
            None => (avail.len(), false),
        };
        let room = cap.saturating_sub(buf.len());
        buf.extend_from_slice(&avail[..take.min(room)]);
        if take > room {
            overflow = true;
        }
        r.consume(take + usize::from(found));
        if found {
            return Ok(if overflow {
                LineRead::TooLong
            } else {
                LineRead::Line
            });
        }
    }
}

/// Kürzt `s` auf höchstens `max` Bytes an einer Zeichengrenze.
pub fn truncate_utf8(s: &mut String, max: usize) -> bool {
    if s.len() <= max {
        return false;
    }
    let mut cut = max;
    while cut > 0 && !s.is_char_boundary(cut) {
        cut -= 1;
    }
    s.truncate(cut);
    s.push_str("\n[output truncated]");
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    const T: Duration = Duration::from_secs(5);

    #[tokio::test]
    async fn runs_with_clean_environment() {
        // Kein Shell-Aufruf: `env` gibt nur aus, was wir setzen.
        let out = Cmd::new("env", T).run().await.unwrap();
        assert!(out.success());
        let text = out.stdout_text();
        let mut lines: Vec<_> = text.lines().collect();
        lines.sort();
        assert_eq!(
            lines,
            vec!["LANG=C.UTF-8".to_string(), format!("PATH={SEARCH_PATH}")]
        );
    }

    #[tokio::test]
    async fn arguments_are_not_interpreted() {
        let out = Cmd::new("echo", T)
            .arg("$(id); `id` && x")
            .run()
            .await
            .unwrap();
        assert_eq!(out.stdout_text(), "$(id); `id` && x\n");
    }

    #[tokio::test]
    async fn missing_program_is_reported() {
        let err = Cmd::new("definitely-not-installed-xyz", T)
            .run()
            .await
            .unwrap_err();
        assert!(matches!(err, ExecError::NotInstalled(_)));
    }

    #[tokio::test]
    async fn timeout_kills_the_child() {
        let err = Cmd::new("sleep", Duration::from_millis(200))
            .arg("30")
            .run()
            .await
            .unwrap_err();
        assert!(matches!(err, ExecError::Timeout { .. }));
    }

    #[tokio::test]
    async fn output_is_capped_without_blocking_the_child() {
        let out = Cmd::new("head", T)
            .args(["-c", "1000000", "/dev/zero"])
            .max_output(1000)
            .run()
            .await
            .unwrap();
        assert!(out.success());
        assert_eq!(out.stdout.len(), 1000);
        assert!(out.truncated);
    }

    #[tokio::test]
    async fn stdin_bytes_reach_the_child() {
        let out = Cmd::new("cat", T)
            .stdin_bytes("a\0b $(x)\n")
            .run()
            .await
            .unwrap();
        assert_eq!(out.stdout, b"a\0b $(x)\n");
        // Ohne stdin_bytes ist stdin leer.
        let out = Cmd::new("cat", T).run().await.unwrap();
        assert!(out.stdout.is_empty());
    }

    #[tokio::test]
    async fn exit_status_is_reported() {
        let out = Cmd::new("false", T).run().await.unwrap();
        assert_eq!(out.status, Some(1));
    }

    #[tokio::test]
    async fn capped_line_reader() {
        let data = b"short\nthis line is way too long\nlast";
        let mut r = tokio::io::BufReader::new(&data[..]);
        let mut buf = Vec::new();
        assert_eq!(
            read_line_capped(&mut r, &mut buf, 10).await.unwrap(),
            LineRead::Line
        );
        assert_eq!(buf, b"short");
        assert_eq!(
            read_line_capped(&mut r, &mut buf, 10).await.unwrap(),
            LineRead::TooLong
        );
        assert_eq!(buf.len(), 10);
        assert_eq!(
            read_line_capped(&mut r, &mut buf, 10).await.unwrap(),
            LineRead::Line
        );
        assert_eq!(buf, b"last");
        assert_eq!(
            read_line_capped(&mut r, &mut buf, 10).await.unwrap(),
            LineRead::Eof
        );
    }

    #[test]
    fn truncation_respects_char_boundaries() {
        let mut s = "aäöü".repeat(10);
        assert!(truncate_utf8(&mut s, 7));
        assert!(s.starts_with("aäö"));
        let mut short = String::from("x");
        assert!(!truncate_utf8(&mut short, 7));
    }
}
