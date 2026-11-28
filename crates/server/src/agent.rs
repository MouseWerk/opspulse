//! Client für den Host-Agent.
//!
//! Jeder Aufruf öffnet eine eigene Verbindung. Das hält den Client einfach
//! und robust (kein Zustand nach einem abgebrochenen Stream). Eine
//! Verbindung zu einem lokalen Unix-Socket kostet weniger als eine
//! Millisekunde.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use futures::Stream;
use opspulse_shared::codec::{read_frame, write_frame};
use opspulse_shared::model::caddy::{
    CaddyApplyResult, CaddyConfigFile, CaddyStatus, CaddyValidation,
};
use opspulse_shared::model::drift::{FileContent, FileHashResult};
use opspulse_shared::model::host::{HostInfo, HostMetrics};
use opspulse_shared::model::systemd::UnitSummary;
use opspulse_shared::names::{AbsolutePath, Sha256Hex};
use opspulse_shared::{
    AgentError, AgentRequest, AgentResponse, CodecError, Outcome, RequestEnvelope, ResponseFrame,
    StreamItem,
};
use tokio::net::UnixStream;

#[derive(Debug, thiserror::Error)]
pub enum AgentCallError {
    #[error("agent unavailable: {0}")]
    Unavailable(String),
    #[error("agent protocol error: {0}")]
    Protocol(String),
    #[error("agent timeout")]
    Timeout,
    #[error("{0}")]
    Remote(AgentError),
}

impl From<CodecError> for AgentCallError {
    fn from(e: CodecError) -> Self {
        match e {
            CodecError::Io(io) => Self::Unavailable(io.to_string()),
            other => Self::Protocol(other.to_string()),
        }
    }
}

/// Stream-Antwort des Agents.
pub type AgentStream =
    std::pin::Pin<Box<dyn Stream<Item = Result<StreamItem, AgentCallError>> + Send>>;

#[derive(Clone)]
pub struct AgentClient {
    inner: Arc<Inner>,
}

struct Inner {
    socket: PathBuf,
    next_id: AtomicU64,
}

/// Zeitlimit je Methode. Paketprüfungen mit Metadaten-Refresh dauern lange.
fn timeout_for(req: &AgentRequest) -> Duration {
    match req {
        AgentRequest::UpdateCheck {
            refresh_metadata: true,
        } => Duration::from_secs(600),
        AgentRequest::UpdateCheck { .. } => Duration::from_secs(180),
        AgentRequest::CaddyApply { .. }
        | AgentRequest::CaddyValidate { .. }
        | AgentRequest::WriteQuadlet { .. }
        | AgentRequest::DeleteQuadlet { .. }
        | AgentRequest::UnitAction { .. }
        | AgentRequest::DaemonReload { .. } => Duration::from_secs(90),
        AgentRequest::FailedLogins { .. } | AgentRequest::JournalQuery(_) => {
            Duration::from_secs(60)
        }
        _ => Duration::from_secs(20),
    }
}

macro_rules! expect {
    ($resp:expr, $variant:path) => {
        match $resp {
            $variant(v) => Ok(v),
            other => Err(AgentCallError::Protocol(format!(
                "unexpected response '{}'",
                other.kind()
            ))),
        }
    };
}

impl AgentClient {
    pub fn new(socket: PathBuf) -> Self {
        Self {
            inner: Arc::new(Inner {
                socket,
                next_id: AtomicU64::new(1),
            }),
        }
    }

    async fn connect(&self) -> Result<UnixStream, AgentCallError> {
        tokio::time::timeout(
            Duration::from_secs(5),
            UnixStream::connect(&self.inner.socket),
        )
        .await
        .map_err(|_| AgentCallError::Timeout)?
        .map_err(|e| AgentCallError::Unavailable(format!("{}: {e}", self.inner.socket.display())))
    }

    fn envelope(&self, request: AgentRequest) -> RequestEnvelope {
        RequestEnvelope::new(self.inner.next_id.fetch_add(1, Ordering::Relaxed), request)
    }

    /// Einfache Anfrage mit genau einer Antwort.
    pub async fn call(&self, request: AgentRequest) -> Result<AgentResponse, AgentCallError> {
        if request.is_streaming() {
            return Err(AgentCallError::Protocol(
                "streaming request sent through call()".into(),
            ));
        }
        let limit = timeout_for(&request);
        let method = request.method();
        let started = std::time::Instant::now();
        let result = tokio::time::timeout(limit, self.call_inner(request))
            .await
            .unwrap_or(Err(AgentCallError::Timeout));
        tracing::debug!(
            method,
            ms = started.elapsed().as_millis() as u64,
            ok = result.is_ok(),
            "agent call"
        );
        result
    }

    async fn call_inner(&self, request: AgentRequest) -> Result<AgentResponse, AgentCallError> {
        let mut stream = self.connect().await?;
        let env = self.envelope(request);
        let id = env.id;
        write_frame(&mut stream, &env).await?;
        let frame: ResponseFrame = read_frame(&mut stream)
            .await?
            .ok_or_else(|| AgentCallError::Unavailable("connection closed by agent".into()))?;
        match frame {
            ResponseFrame::Reply { id: rid, outcome } if rid == id => match outcome {
                Outcome::Ok(resp) => Ok(resp),
                Outcome::Err(e) => Err(AgentCallError::Remote(e)),
            },
            other => Err(AgentCallError::Protocol(format!(
                "unexpected frame for request {id}: id {}",
                other.id()
            ))),
        }
    }

    /// Stream-Anfrage. Der Stream endet mit dem `StreamEnd` des Agents oder
    /// wenn der Aufrufer ihn fallen lässt (dann wird die Verbindung geschlossen).
    pub async fn stream(&self, request: AgentRequest) -> Result<AgentStream, AgentCallError> {
        if !request.is_streaming() {
            return Err(AgentCallError::Protocol(
                "non-streaming request sent through stream()".into(),
            ));
        }
        let mut conn = self.connect().await?;
        let env = self.envelope(request);
        let id = env.id;
        write_frame(&mut conn, &env).await?;

        Ok(Box::pin(async_stream::stream! {
            loop {
                let frame: Result<Option<ResponseFrame>, CodecError> = read_frame(&mut conn).await;
                match frame {
                    Ok(Some(ResponseFrame::StreamItem { id: rid, item })) if rid == id => yield Ok(item),
                    Ok(Some(ResponseFrame::StreamEnd { error: None, .. })) => break,
                    Ok(Some(ResponseFrame::StreamEnd { error: Some(e), .. }))
                    | Ok(Some(ResponseFrame::Reply { outcome: Outcome::Err(e), .. })) => {
                        yield Err(AgentCallError::Remote(e));
                        break;
                    }
                    Ok(Some(other)) => {
                        yield Err(AgentCallError::Protocol(format!("unexpected frame id {}", other.id())));
                        break;
                    }
                    Ok(None) => {
                        yield Err(AgentCallError::Unavailable("stream closed by agent".into()));
                        break;
                    }
                    Err(e) => {
                        yield Err(e.into());
                        break;
                    }
                }
            }
        }))
    }

    // --- Typisierte Kurzformen für die Hintergrund-Worker ------------------

    pub async fn host_info(&self) -> Result<HostInfo, AgentCallError> {
        expect!(
            self.call(AgentRequest::HostInfo).await?,
            AgentResponse::HostInfo
        )
    }

    pub async fn host_metrics(&self) -> Result<HostMetrics, AgentCallError> {
        expect!(
            self.call(AgentRequest::HostMetrics).await?,
            AgentResponse::HostMetrics
        )
    }

    pub async fn list_units(
        &self,
        params: opspulse_shared::model::systemd::ListUnitsParams,
    ) -> Result<Vec<UnitSummary>, AgentCallError> {
        expect!(
            self.call(AgentRequest::ListUnits(params)).await?,
            AgentResponse::Units
        )
    }

    pub async fn caddy_status(&self) -> Result<CaddyStatus, AgentCallError> {
        expect!(
            self.call(AgentRequest::CaddyStatus).await?,
            AgentResponse::CaddyStatus
        )
    }

    pub async fn caddy_read(&self) -> Result<CaddyConfigFile, AgentCallError> {
        expect!(
            self.call(AgentRequest::CaddyReadConfig).await?,
            AgentResponse::CaddyConfig
        )
    }

    pub async fn caddy_validate(
        &self,
        caddyfile: String,
    ) -> Result<CaddyValidation, AgentCallError> {
        expect!(
            self.call(AgentRequest::CaddyValidate { caddyfile }).await?,
            AgentResponse::CaddyValidation
        )
    }

    pub async fn caddy_apply(
        &self,
        caddyfile: String,
        expected_current_sha256: Option<Sha256Hex>,
    ) -> Result<CaddyApplyResult, AgentCallError> {
        expect!(
            self.call(AgentRequest::CaddyApply {
                caddyfile,
                expected_current_sha256
            })
            .await?,
            AgentResponse::CaddyApplied
        )
    }

    pub async fn hash_files(
        &self,
        paths: Vec<AbsolutePath>,
    ) -> Result<Vec<FileHashResult>, AgentCallError> {
        expect!(
            self.call(AgentRequest::HashFiles { paths }).await?,
            AgentResponse::FileHashes
        )
    }

    pub async fn read_file(
        &self,
        path: AbsolutePath,
        max_bytes: u32,
    ) -> Result<FileContent, AgentCallError> {
        expect!(
            self.call(AgentRequest::ReadFile { path, max_bytes })
                .await?,
            AgentResponse::FileContent
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use opspulse_shared::AgentErrorCode;
    use tokio::net::UnixListener;

    /// Minimaler Fake-Agent: beantwortet genau eine Anfrage.
    async fn fake_agent(path: PathBuf, reply: Outcome) {
        let listener = UnixListener::bind(&path).unwrap();
        tokio::spawn(async move {
            let (mut s, _) = listener.accept().await.unwrap();
            let env: RequestEnvelope = read_frame(&mut s).await.unwrap().unwrap();
            write_frame(
                &mut s,
                &ResponseFrame::Reply {
                    id: env.id,
                    outcome: reply,
                },
            )
            .await
            .unwrap();
        });
    }

    #[tokio::test]
    async fn call_roundtrip_and_remote_error() {
        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("a.sock");
        fake_agent(
            sock.clone(),
            Outcome::Ok(AgentResponse::Pong {
                agent_version: "x".into(),
                protocol_version: 1,
            }),
        )
        .await;
        let c = AgentClient::new(sock.clone());
        let r = c.call(AgentRequest::Ping).await.unwrap();
        assert_eq!(r.kind(), "pong");

        let sock2 = dir.path().join("b.sock");
        fake_agent(
            sock2.clone(),
            Outcome::Err(AgentError::new(AgentErrorCode::Forbidden, "nope")),
        )
        .await;
        let c = AgentClient::new(sock2);
        let e = c.call(AgentRequest::Ping).await.unwrap_err();
        assert!(matches!(
            e,
            AgentCallError::Remote(AgentError {
                code: AgentErrorCode::Forbidden,
                ..
            })
        ));
    }

    #[tokio::test]
    async fn missing_socket_is_unavailable() {
        let c = AgentClient::new(PathBuf::from("/nonexistent/opspulse.sock"));
        let e = c.call(AgentRequest::Ping).await.unwrap_err();
        assert!(matches!(e, AgentCallError::Unavailable(_)));
    }
}
