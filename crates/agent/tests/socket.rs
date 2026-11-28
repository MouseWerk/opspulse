//! Integrationstest: startet das Binary mit einer temporären Konfiguration
//! und spricht über den Unix-Socket mit ihm.

use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use opspulse_shared::codec::{read_frame, write_frame};
use opspulse_shared::model::systemd::UnitAction;
use opspulse_shared::names::{Scope, UnitName};
use opspulse_shared::{
    AgentErrorCode, AgentRequest, AgentResponse, Outcome, PROTOCOL_VERSION, RequestEnvelope,
    ResponseFrame,
};
use tokio::net::UnixStream;
use tokio::process::{Child, Command};

struct Agent {
    child: Child,
    _dir: tempfile::TempDir,
    socket: std::path::PathBuf,
}

async fn start(extra_config: &str) -> Agent {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("agent.sock");
    let config = dir.path().join("agent.toml");
    std::fs::write(
        &config,
        format!(
            "socket_path = \"{}\"\nsocket_group = \"\"\nallowed_peer_uids = [{}]\n{extra_config}\n",
            socket.display(),
            nix::unistd::getuid().as_raw()
        ),
    )
    .unwrap();
    let child = Command::new(env!("CARGO_BIN_EXE_opspulse-agent"))
        .arg("--config")
        .arg(&config)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    for _ in 0..100 {
        if UnixStream::connect(&socket).await.is_ok() {
            return Agent {
                child,
                _dir: dir,
                socket,
            };
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("agent did not start listening");
}

async fn call(stream: &mut UnixStream, id: u64, req: AgentRequest) -> Outcome {
    write_frame(stream, &RequestEnvelope::new(id, req))
        .await
        .unwrap();
    match read_frame::<_, ResponseFrame>(stream)
        .await
        .unwrap()
        .unwrap()
    {
        ResponseFrame::Reply { id: got, outcome } => {
            assert_eq!(got, id);
            outcome
        }
        other => panic!("unexpected frame {other:?}"),
    }
}

#[tokio::test]
async fn ping_host_info_and_forbidden_mutation() {
    let mut agent = start("").await;
    let mut s = UnixStream::connect(&agent.socket).await.unwrap();

    match call(&mut s, 1, AgentRequest::Ping).await {
        Outcome::Ok(AgentResponse::Pong {
            protocol_version, ..
        }) => assert_eq!(protocol_version, PROTOCOL_VERSION),
        other => panic!("ping: {other:?}"),
    }

    match call(&mut s, 2, AgentRequest::HostInfo).await {
        Outcome::Ok(AgentResponse::HostInfo(info)) => {
            assert!(!info.hostname.is_empty());
            assert_eq!(info.protocol_version, PROTOCOL_VERSION);
            assert!(!info.distro.kernel_release.is_empty());
        }
        other => panic!("host_info: {other:?}"),
    }

    // Verändernde Anfrage bei `allow_mutations = false`.
    let req = AgentRequest::UnitAction {
        scope: Scope::System,
        unit: UnitName::parse("caddy.service").unwrap(),
        action: UnitAction::Restart,
    };
    match call(&mut s, 3, req).await {
        Outcome::Err(e) => {
            assert_eq!(e.code, AgentErrorCode::Forbidden);
            assert!(e.message.contains("allow_mutations"), "{}", e.message);
        }
        other => panic!("mutation: {other:?}"),
    }
    // Die Verbindung bleibt nach einem Fehler nutzbar.
    assert!(matches!(
        call(&mut s, 4, AgentRequest::Ping).await,
        Outcome::Ok(AgentResponse::Pong { .. })
    ));

    // Ein Client mit anderer Protokollversion bekommt VersionMismatch.
    let mut env = serde_json::to_value(RequestEnvelope::new(5, AgentRequest::Ping)).unwrap();
    env["protocol_version"] = serde_json::json!(PROTOCOL_VERSION + 1);
    write_frame(&mut s, &env).await.unwrap();
    match read_frame::<_, ResponseFrame>(&mut s)
        .await
        .unwrap()
        .unwrap()
    {
        ResponseFrame::Reply {
            id: 5,
            outcome: Outcome::Err(e),
        } => assert_eq!(e.code, AgentErrorCode::VersionMismatch),
        other => panic!("version: {other:?}"),
    }

    // Unbekannte Methoden und ungültige Namen sind InvalidRequest, nicht fatal.
    let bad = serde_json::json!({
        "id": 6,
        "protocol_version": PROTOCOL_VERSION,
        "request": { "method": "exec", "params": { "cmd": "id" } }
    });
    write_frame(&mut s, &bad).await.unwrap();
    match read_frame::<_, ResponseFrame>(&mut s)
        .await
        .unwrap()
        .unwrap()
    {
        ResponseFrame::Reply {
            id: 6,
            outcome: Outcome::Err(e),
        } => assert_eq!(e.code, AgentErrorCode::InvalidRequest),
        other => panic!("invalid: {other:?}"),
    }

    // Socket-Modus 0660, sauberes Beenden entfernt die Datei.
    let mode = std::os::unix::fs::PermissionsExt::mode(
        &std::fs::metadata(&agent.socket).unwrap().permissions(),
    );
    assert_eq!(mode & 0o777, 0o660);
    drop(s);
    let pid = nix::unistd::Pid::from_raw(agent.child.id().unwrap() as i32);
    nix::sys::signal::kill(pid, nix::sys::signal::Signal::SIGTERM).unwrap();
    let status = tokio::time::timeout(Duration::from_secs(15), agent.child.wait())
        .await
        .expect("agent did not stop")
        .unwrap();
    assert!(status.success());
    assert!(
        !Path::new(&agent.socket).exists(),
        "socket file must be removed"
    );
}

#[tokio::test]
async fn journal_limits_are_checked_before_running() {
    let agent = start("").await;
    let mut s = UnixStream::connect(&agent.socket).await.unwrap();
    let q = opspulse_shared::model::journal::JournalQuery {
        scope: Scope::System,
        units: vec![],
        since: None,
        until: None,
        after_cursor: None,
        max_priority: None,
        contains: None,
        max_entries: 0,
    };
    match call(&mut s, 1, AgentRequest::JournalQuery(q.clone())).await {
        Outcome::Err(e) => assert_eq!(e.code, AgentErrorCode::InvalidRequest),
        other => panic!("{other:?}"),
    }
    // Streams melden Fehler vor dem Start als StreamEnd.
    let mut follow = q;
    follow.max_entries = 0;
    write_frame(
        &mut s,
        &RequestEnvelope::new(2, AgentRequest::JournalFollow(follow)),
    )
    .await
    .unwrap();
    match read_frame::<_, ResponseFrame>(&mut s)
        .await
        .unwrap()
        .unwrap()
    {
        ResponseFrame::StreamEnd {
            id: 2,
            error: Some(e),
        } => assert_eq!(e.code, AgentErrorCode::InvalidRequest),
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn unlisted_peers_are_rejected_when_not_root() {
    // Als root (Standard im Testcontainer) ist die UID immer erlaubt; dann nur
    // prüfen, dass `peer_allowed` die Regel umsetzt.
    let cfg = opspulse_agent::config::Config::default();
    assert!(opspulse_agent::server::peer_allowed(&cfg, 0));
    assert!(!opspulse_agent::server::peer_allowed(&cfg, 1000));
    let cfg = opspulse_agent::config::Config {
        allowed_peer_uids: vec![1000],
        ..cfg
    };
    assert!(opspulse_agent::server::peer_allowed(&cfg, 1000));
    assert!(!opspulse_agent::server::peer_allowed(&cfg, 1001));
}

#[tokio::test]
async fn a_second_agent_refuses_to_take_over_a_live_socket() {
    let agent = start("").await;
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("agent.toml");
    std::fs::write(
        &config,
        format!(
            "socket_path = \"{}\"\nsocket_group = \"\"\n",
            agent.socket.display()
        ),
    )
    .unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_opspulse-agent"))
        .arg("--config")
        .arg(&config)
        .output()
        .await
        .unwrap();
    assert!(!out.status.success());
    // Der erste Agent läuft weiter.
    let mut s = UnixStream::connect(&agent.socket).await.unwrap();
    assert!(matches!(
        call(&mut s, 1, AgentRequest::Ping).await,
        Outcome::Ok(_)
    ));
}
