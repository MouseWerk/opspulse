//! Test-Agent für die Oberflächentests.
//!
//! Spricht dasselbe Protokoll wie `opspulse-agent` (gleiche Typen aus `opspulse-shared`,
//! gleiches Framing) und antwortet aus festen Testdaten. Er liest und ändert nichts am Host:
//! verändernde Anfragen lehnt er ab wie ein Agent mit abgeschalteter Steuerung.
//! Optional stellt er eine kleine Docker-kompatible HTTP-API bereit, damit auch die
//! Container-Seiten Inhalt haben.
//!
//! Nicht für den Betrieb gedacht und nicht Teil der Installation.

mod docker;
mod fixtures;

use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, bail};
use clap::Parser;
use opspulse_shared::codec::{read_frame, write_frame};
use opspulse_shared::{
    AgentError, AgentErrorCode, Outcome, PROTOCOL_VERSION, RequestEnvelope, ResponseFrame,
    StreamItem,
};
use tokio::net::{UnixListener, UnixStream};

#[derive(Debug, Parser)]
#[command(
    name = "opspulse-fake-agent",
    version,
    about = "Test agent with fixed fixtures (never for production)"
)]
struct Args {
    /// Unix-Socket, auf dem der Test-Agent lauscht.
    #[arg(long, env = "OPSPULSE_FAKE_AGENT_SOCKET")]
    socket: PathBuf,

    /// Adresse für die Docker-kompatible API, z. B. 127.0.0.1:2376. Leer: aus.
    #[arg(long, env = "OPSPULSE_FAKE_DOCKER_LISTEN")]
    docker_listen: Option<std::net::SocketAddr>,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args = Args::parse();
    let listener = bind(&args.socket)?;
    eprintln!(
        "opspulse-fake-agent: Agent-Socket {}",
        args.socket.display()
    );

    if let Some(addr) = args.docker_listen {
        let tcp = tokio::net::TcpListener::bind(addr)
            .await
            .with_context(|| format!("bind {addr}"))?;
        eprintln!("opspulse-fake-agent: Docker-API http://{addr}");
        tokio::spawn(async move {
            if let Err(e) = axum::serve(tcp, docker::router()).await {
                eprintln!("opspulse-fake-agent: Docker-API beendet: {e}");
            }
        });
    }

    let socket = args.socket.clone();
    tokio::select! {
        r = accept_loop(listener) => r?,
        _ = tokio::signal::ctrl_c() => {}
    }
    let _ = std::fs::remove_file(&socket);
    Ok(())
}

fn bind(path: &Path) -> anyhow::Result<UnixListener> {
    if let Ok(meta) = std::fs::symlink_metadata(path) {
        use std::os::unix::fs::FileTypeExt;
        if !meta.file_type().is_socket() {
            bail!("{} existiert und ist kein Socket", path.display());
        }
        std::fs::remove_file(path).with_context(|| format!("remove {}", path.display()))?;
    }
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir).with_context(|| format!("create {}", dir.display()))?;
    }
    UnixListener::bind(path).with_context(|| format!("bind {}", path.display()))
}

async fn accept_loop(listener: UnixListener) -> anyhow::Result<()> {
    loop {
        let (stream, _) = listener.accept().await?;
        tokio::spawn(serve(stream));
    }
}

/// Eine Verbindung: Anfragen nacheinander, Streams bis die Gegenseite schließt.
async fn serve(mut stream: UnixStream) {
    loop {
        let env: RequestEnvelope = match read_frame(&mut stream).await {
            Ok(Some(env)) => env,
            Ok(None) => return,
            Err(e) => {
                eprintln!("opspulse-fake-agent: ungültiger Frame: {e}");
                return;
            }
        };
        let id = env.id;
        if env.protocol_version != PROTOCOL_VERSION {
            let err = AgentError::new(
                AgentErrorCode::VersionMismatch,
                format!(
                    "fake agent speaks protocol {PROTOCOL_VERSION}, server sent {}",
                    env.protocol_version
                ),
            );
            let _ = write_frame(
                &mut stream,
                &ResponseFrame::Reply {
                    id,
                    outcome: Outcome::Err(err),
                },
            )
            .await;
            return;
        }

        if env.request.is_streaming() {
            let opspulse_shared::AgentRequest::JournalFollow(q) = env.request else {
                return;
            };
            for entry in fixtures::journal_entries(&q, 50) {
                let frame = ResponseFrame::StreamItem {
                    id,
                    item: StreamItem::JournalEntry(entry),
                };
                if write_frame(&mut stream, &frame).await.is_err() {
                    return;
                }
            }
            // Danach alle zwei Sekunden ein neuer Eintrag, bis der Server die Verbindung schließt.
            let mut n = 0u64;
            loop {
                tokio::time::sleep(Duration::from_secs(2)).await;
                n += 1;
                let frame = ResponseFrame::StreamItem {
                    id,
                    item: StreamItem::JournalEntry(fixtures::live_entry(&q, n)),
                };
                if write_frame(&mut stream, &frame).await.is_err() {
                    return;
                }
            }
        }

        let outcome: Outcome = fixtures::answer(&env.request).into();
        if write_frame(&mut stream, &ResponseFrame::Reply { id, outcome })
            .await
            .is_err()
        {
            return;
        }
    }
}
