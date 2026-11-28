//! Unix-Socket-Server: Verbindungen annehmen, Anfragen lesen, Antworten schreiben.

use std::os::unix::fs::{FileTypeExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use nix::sys::stat::{Mode, umask};
use nix::unistd::Group;
use opspulse_shared::codec::{read_frame, write_frame};
use opspulse_shared::{
    AgentError, AgentErrorCode, AgentRequest, CodecError, Outcome, PROTOCOL_VERSION,
    RequestEnvelope, ResponseFrame, StreamItem,
};
use serde_json::Value;
use tokio::io::AsyncReadExt;
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, mpsc, watch};

use crate::config::{Config, ConfigError};
use crate::error::Error;
use crate::handler::Agent;
use crate::journal;

#[derive(Debug, thiserror::Error)]
pub enum ServerError {
    #[error(transparent)]
    Config(#[from] ConfigError),
    #[error("another agent is already listening on {0}")]
    AlreadyRunning(PathBuf),
    #[error("{path} exists and is not a socket; refusing to remove it")]
    NotASocket { path: PathBuf },
    #[error("group `{0}` does not exist (socket_group)")]
    UnknownGroup(String),
    #[error("{context}: {source}")]
    Io {
        context: String,
        source: std::io::Error,
    },
}

fn io_ctx(context: impl Into<String>) -> impl FnOnce(std::io::Error) -> ServerError {
    let context = context.into();
    move |source| ServerError::Io { context, source }
}

pub struct Server {
    agent: Arc<Agent>,
    listener: UnixListener,
    socket_path: PathBuf,
    connections: Arc<Semaphore>,
    streams: Arc<Semaphore>,
}

/// Darf diese UID mit dem Agent sprechen? Root immer, sonst nur gelistete UIDs.
pub fn peer_allowed(cfg: &Config, uid: u32) -> bool {
    uid == 0 || cfg.allowed_peer_uids.contains(&uid)
}

impl Server {
    /// Legt den Socket an (0660, root:`socket_group`) und meldet `READY=1` an systemd.
    pub async fn bind(cfg: Config) -> Result<Self, ServerError> {
        let agent = Arc::new(Agent::new(cfg)?);
        let cfg = &agent.cfg;
        let path = cfg.socket_path.clone();

        if let Some(parent) = path.parent() {
            if !parent.exists() {
                std::fs::create_dir_all(parent)
                    .map_err(io_ctx(format!("creating {}", parent.display())))?;
                std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o750))
                    .map_err(io_ctx(format!("setting mode of {}", parent.display())))?;
            }
        }
        remove_stale_socket(&path).await?;

        let gid = if cfg.socket_group.is_empty() {
            None
        } else {
            let g = Group::from_name(&cfg.socket_group)
                .map_err(|e| ServerError::Io {
                    context: "looking up socket_group".into(),
                    source: std::io::Error::other(e),
                })?
                .ok_or_else(|| ServerError::UnknownGroup(cfg.socket_group.clone()))?;
            Some(g.gid.as_raw())
        };

        // Der Socket soll nie kurzzeitig offener sein als 0660.
        let old = umask(Mode::from_bits_truncate(0o117));
        let bound = UnixListener::bind(&path);
        umask(old);
        let listener = bound.map_err(io_ctx(format!("binding {}", path.display())))?;
        if let Some(gid) = gid {
            std::os::unix::fs::chown(&path, Some(0), Some(gid))
                .map_err(io_ctx(format!("chown of {}", path.display())))?;
        }
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o660))
            .map_err(io_ctx(format!("chmod of {}", path.display())))?;

        let connections = Arc::new(Semaphore::new(cfg.limits.max_connections as usize));
        let streams = Arc::new(Semaphore::new(cfg.limits.max_streams as usize));
        notify("READY=1");
        tracing::info!(socket = %path.display(), "listening");
        Ok(Self {
            agent,
            listener,
            socket_path: path,
            connections,
            streams,
        })
    }

    /// Nimmt Verbindungen an, bis `shutdown` auf `true` wechselt. Danach
    /// warten laufende Verbindungen bis zu 10 Sekunden, der Socket wird gelöscht.
    pub async fn run(self, mut shutdown: watch::Receiver<bool>) {
        loop {
            tokio::select! {
                _ = shutdown.changed() => break,
                accepted = self.listener.accept() => {
                    let stream = match accepted {
                        Ok((s, _)) => s,
                        Err(e) => {
                            tracing::warn!(error = %e, "accept failed");
                            tokio::time::sleep(Duration::from_millis(50)).await;
                            continue;
                        }
                    };
                    let agent = self.agent.clone();
                    let streams = self.streams.clone();
                    let sd = shutdown.clone();
                    match self.connections.clone().try_acquire_owned() {
                        Ok(permit) => {
                            tokio::spawn(connection(agent, stream, permit, streams, sd));
                        }
                        Err(_) => {
                            tokio::spawn(reject(
                                stream,
                                AgentErrorCode::Busy,
                                "too many concurrent connections".into(),
                            ));
                        }
                    }
                }
            }
        }
        notify("STOPPING=1");
        let max = self.agent.cfg.limits.max_connections;
        let drain = self.connections.acquire_many(max);
        if tokio::time::timeout(Duration::from_secs(10), drain)
            .await
            .is_err()
        {
            tracing::warn!("connections still open after 10s, closing them");
        }
        if let Err(e) = std::fs::remove_file(&self.socket_path) {
            tracing::warn!(error = %e, "could not remove the socket file");
        }
    }
}

async fn remove_stale_socket(path: &Path) -> Result<(), ServerError> {
    match std::fs::symlink_metadata(path) {
        Ok(m) if m.file_type().is_socket() => {
            if UnixStream::connect(path).await.is_ok() {
                return Err(ServerError::AlreadyRunning(path.to_path_buf()));
            }
            std::fs::remove_file(path).map_err(io_ctx(format!("removing stale {}", path.display())))
        }
        Ok(_) => Err(ServerError::NotASocket {
            path: path.to_path_buf(),
        }),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(ServerError::Io {
            context: format!("inspecting {}", path.display()),
            source: e,
        }),
    }
}

/// Meldet einen Zustand an systemd (`Type=notify`). Ohne `NOTIFY_SOCKET` passiert nichts.
fn notify(state: &str) {
    use std::os::linux::net::SocketAddrExt;
    use std::os::unix::net::{SocketAddr, UnixDatagram};
    let Some(target) = std::env::var_os("NOTIFY_SOCKET") else {
        return;
    };
    let bytes = std::os::unix::ffi::OsStrExt::as_bytes(target.as_os_str());
    let Ok(sock) = UnixDatagram::unbound() else {
        return;
    };
    let sent = match bytes.strip_prefix(b"@") {
        Some(name) => SocketAddr::from_abstract_name(name)
            .and_then(|a| sock.send_to_addr(state.as_bytes(), &a)),
        None => sock.send_to(state.as_bytes(), Path::new(&target)),
    };
    if let Err(e) = sent {
        tracing::warn!(error = %e, "sd_notify failed");
    }
}

fn error_frame(id: u64, code: AgentErrorCode, message: impl Into<String>) -> ResponseFrame {
    ResponseFrame::Reply {
        id,
        outcome: Outcome::Err(AgentError::new(code, message)),
    }
}

/// Beantwortet die erste Anfrage mit einem Fehler und schließt die Verbindung.
async fn reject(mut stream: UnixStream, code: AgentErrorCode, message: String) {
    let first =
        tokio::time::timeout(Duration::from_secs(5), read_frame::<_, Value>(&mut stream)).await;
    let id = match first {
        Ok(Ok(Some(v))) => v.get("id").and_then(Value::as_u64).unwrap_or(0),
        _ => 0,
    };
    let _ = write_frame(&mut stream, &error_frame(id, code, message)).await;
}

async fn connection(
    agent: Arc<Agent>,
    stream: UnixStream,
    _permit: OwnedSemaphorePermit,
    streams: Arc<Semaphore>,
    mut shutdown: watch::Receiver<bool>,
) {
    let uid = match stream.peer_cred() {
        Ok(c) => c.uid(),
        Err(e) => {
            tracing::warn!(error = %e, "cannot read peer credentials, dropping connection");
            return;
        }
    };
    if !peer_allowed(&agent.cfg, uid) {
        tracing::warn!(peer_uid = uid, "peer uid is not allowed");
        reject(
            stream,
            AgentErrorCode::Forbidden,
            format!("uid {uid} is not allowed to use this agent"),
        )
        .await;
        return;
    }

    let mut stream = stream;
    let idle = agent.cfg.limits.idle_timeout();
    loop {
        let read = tokio::select! {
            _ = shutdown.changed() => return,
            r = tokio::time::timeout(idle, read_frame::<_, Value>(&mut stream)) => r,
        };
        let raw = match read {
            Err(_) => return, // untätig
            Ok(Ok(Some(v))) => v,
            Ok(Ok(None)) => return,
            Ok(Err(CodecError::Json(e))) => {
                let _ = write_frame(
                    &mut stream,
                    &error_frame(
                        0,
                        AgentErrorCode::InvalidRequest,
                        format!("malformed frame: {e}"),
                    ),
                )
                .await;
                return;
            }
            Ok(Err(e @ CodecError::FrameTooLarge { .. })) => {
                let _ = write_frame(
                    &mut stream,
                    &error_frame(0, AgentErrorCode::PayloadTooLarge, e.to_string()),
                )
                .await;
                return;
            }
            Ok(Err(e)) => {
                tracing::debug!(error = %e, "connection ended");
                return;
            }
        };

        let id = raw.get("id").and_then(Value::as_u64).unwrap_or(0);
        let version = raw.get("protocol_version").and_then(Value::as_u64);
        if version != Some(u64::from(PROTOCOL_VERSION)) {
            let msg = format!(
                "agent speaks protocol version {PROTOCOL_VERSION}, request carries {}",
                version.map_or("none".to_string(), |v| v.to_string())
            );
            tracing::warn!(peer_uid = uid, id, "{msg}");
            if write_frame(
                &mut stream,
                &error_frame(id, AgentErrorCode::VersionMismatch, msg),
            )
            .await
            .is_err()
            {
                return;
            }
            continue;
        }
        let env: RequestEnvelope = match serde_json::from_value(raw) {
            Ok(e) => e,
            Err(e) => {
                let frame = error_frame(
                    id,
                    AgentErrorCode::InvalidRequest,
                    format!("invalid request: {e}"),
                );
                if write_frame(&mut stream, &frame).await.is_err() {
                    return;
                }
                continue;
            }
        };

        if env.request.is_streaming() {
            serve_stream(&agent, env, uid, stream, &streams, &mut shutdown).await;
            // Ein Stream endet mit dem Schließen der Verbindung.
            return;
        }
        if !serve_simple(&agent, env, uid, &mut stream).await {
            return;
        }
    }
}

fn log_request(method: &str, uid: u32, started: Instant, result: &str) {
    tracing::info!(
        method,
        peer_uid = uid,
        duration_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
        result,
        "request"
    );
}

fn code_name(code: AgentErrorCode) -> String {
    serde_json::to_value(code)
        .ok()
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_else(|| "error".into())
}

/// Gibt `false` zurück, wenn die Verbindung nicht weiter nutzbar ist.
async fn serve_simple(
    agent: &Agent,
    env: RequestEnvelope,
    uid: u32,
    stream: &mut UnixStream,
) -> bool {
    let started = Instant::now();
    let method = env.request.method();
    let result = agent.handle(env.request).await;
    log_request(
        method,
        uid,
        started,
        &match &result {
            Ok(_) => "ok".to_string(),
            Err(e) => code_name(e.code),
        },
    );
    let frame = ResponseFrame::Reply {
        id: env.id,
        outcome: Outcome::from(result),
    };
    match write_frame(stream, &frame).await {
        Ok(()) => true,
        // Eine zu große Antwort ist ein Fehler dieser Anfrage, die Verbindung bleibt nutzbar.
        Err(CodecError::FrameTooLarge { len, max }) => {
            let frame = error_frame(
                env.id,
                AgentErrorCode::PayloadTooLarge,
                format!("the response of {len} bytes exceeds the frame limit of {max} bytes"),
            );
            write_frame(stream, &frame).await.is_ok()
        }
        Err(_) => false,
    }
}

async fn serve_stream(
    agent: &Arc<Agent>,
    env: RequestEnvelope,
    uid: u32,
    mut stream: UnixStream,
    streams: &Arc<Semaphore>,
    shutdown: &mut watch::Receiver<bool>,
) {
    let started = Instant::now();
    let id = env.id;
    let method = env.request.method();
    let AgentRequest::JournalFollow(query) = env.request.clone() else {
        return;
    };
    let end = |error: Option<AgentError>| ResponseFrame::StreamEnd { id, error };

    if let Err(e) = agent.check(&env.request) {
        let err = AgentError::from(e);
        log_request(method, uid, started, &code_name(err.code));
        let _ = write_frame(&mut stream, &end(Some(err))).await;
        return;
    }
    let Ok(_permit) = streams.clone().try_acquire_owned() else {
        log_request(method, uid, started, "busy");
        let err = AgentError::from(Error::Busy("too many concurrent streams".into()));
        let _ = write_frame(&mut stream, &end(Some(err))).await;
        return;
    };

    let (tx, mut rx) = mpsc::channel::<StreamItem>(256);
    let producer = {
        let agent = agent.clone();
        tokio::spawn(async move { journal::follow(&agent.policy, &query, tx).await })
    };
    let (mut reader, mut writer) = stream.into_split();
    // Eine Leseoperation erkennt, dass der Client trennt (oder Unerlaubtes sendet).
    let mut watcher = Box::pin(async move {
        let mut b = [0u8; 1];
        let _ = reader.read(&mut b).await;
    });

    let mut client_gone = false;
    let mut producer_done = false;
    loop {
        tokio::select! {
            item = rx.recv() => match item {
                Some(item) => {
                    let frame = ResponseFrame::StreamItem { id, item };
                    let sent = tokio::time::timeout(
                        Duration::from_secs(30),
                        write_frame(&mut writer, &frame),
                    ).await;
                    if !matches!(sent, Ok(Ok(()))) {
                        client_gone = true;
                        break;
                    }
                }
                None => {
                    producer_done = true;
                    break;
                }
            },
            _ = &mut watcher => {
                client_gone = true;
                break;
            }
            _ = shutdown.changed() => break,
        }
    }

    let mut error = None;
    let result = if producer_done {
        match producer.await {
            Ok(Err(e)) => {
                let err = AgentError::from(e);
                error = Some(err.clone());
                code_name(err.code)
            }
            _ => "ok".to_string(),
        }
    } else {
        // `kill_on_drop` beendet journalctl, sobald die Aufgabe abgebrochen ist.
        producer.abort();
        "ok".to_string()
    };
    log_request(
        method,
        uid,
        started,
        if client_gone {
            "client_closed"
        } else {
            &result
        },
    );
    if !client_gone {
        let _ = write_frame(&mut writer, &end(error)).await;
    }
}
