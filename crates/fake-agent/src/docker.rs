//! Kleinster Teil der Docker-kompatiblen API, den `opspulse-server` (bollard) abfragt:
//! Version, Liste, Details, Ressourcen und Logs. Start, Stopp und Neustart antworten mit
//! 204, ändern aber nichts.

use std::convert::Infallible;
use std::time::Duration;

use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::Request;
use axum::http::{HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use chrono::{Duration as ChronoDuration, SecondsFormat, Utc};
use serde_json::{Value, json};

pub fn router() -> Router {
    Router::new().fallback(handle)
}

struct Fake {
    id: &'static str,
    name: &'static str,
    image: &'static str,
    state: &'static str,
    status: &'static str,
    /// Minuten seit dem Start (oder seit dem Ende bei beendeten Containern)
    minutes: i64,
    exit_code: i64,
    oom: bool,
    health: Option<(&'static str, i64)>,
    restarts: i64,
    ports: &'static [(u16, u16)],
    unit: Option<&'static str>,
    cpu_permille: u64,
    mem_mib: u64,
}

const CONTAINERS: &[Fake] = &[
    Fake {
        id: "a1f3c0de9b7a4e2f8c1d0b9a8e7f6d5c4b3a2918e7d6c5b4a39281706f5e4d3c",
        name: "web",
        image: "ghcr.io/example/web:1.8.2",
        state: "running",
        status: "Up 3 days (healthy)",
        minutes: 4410,
        exit_code: 0,
        oom: false,
        health: Some(("healthy", 0)),
        restarts: 0,
        ports: &[(8080, 8080)],
        unit: Some("web.service"),
        cpu_permille: 34,
        mem_mib: 212,
    },
    Fake {
        id: "b2e4d1ef0c8b5f3a9d2e1c0b9f8a7e6d5c4b3a29f8e7d6c5b4a3928170615f4e",
        name: "worker",
        image: "ghcr.io/example/worker:1.8.2",
        state: "running",
        status: "Up 3 days",
        minutes: 4405,
        exit_code: 0,
        oom: false,
        health: None,
        restarts: 0,
        ports: &[],
        unit: Some("worker.service"),
        cpu_permille: 121,
        mem_mib: 486,
    },
    Fake {
        id: "c3f5e2f01d9c6a4b0e3f2d1c0a9b8f7e6d5c4b3a0f9e8d7c6b5a4938271605f4",
        name: "grafana",
        image: "docker.io/grafana/grafana-oss:11.3.1",
        state: "running",
        status: "Up 2 minutes (unhealthy)",
        minutes: 2,
        exit_code: 0,
        oom: false,
        health: Some(("unhealthy", 4)),
        restarts: 6,
        ports: &[(3000, 3000)],
        unit: None,
        cpu_permille: 8,
        mem_mib: 97,
    },
    Fake {
        id: "d4a6f3a12e0d7b5c1f4a3e2d1b0c9a8f7e6d5c4b1a0f9e8d7c6b5a4938271605",
        name: "postgres-exporter-with-a-really-long-container-name",
        image: "quay.io/prometheuscommunity/postgres-exporter:v0.16.0",
        state: "running",
        status: "Up 9 days",
        minutes: 12960,
        exit_code: 0,
        oom: false,
        health: None,
        restarts: 0,
        ports: &[(9187, 9187)],
        unit: None,
        cpu_permille: 2,
        mem_mib: 18,
    },
    Fake {
        id: "e5b7a4b23f1e8c6d2a5b4f3e2c1d0b9a8f7e6d5c2b1a0f9e8d7c6b5a49382716",
        name: "migrate",
        image: "ghcr.io/example/web:1.8.2",
        state: "exited",
        status: "Exited (137) 5 hours ago",
        minutes: 300,
        exit_code: 137,
        oom: true,
        health: None,
        restarts: 0,
        ports: &[],
        unit: None,
        cpu_permille: 0,
        mem_mib: 0,
    },
    Fake {
        id: "f6c8b5c34a2f9d7e3b6c5a4f3d2e1c0b9a8f7e6d3c2b1a0f9e8d7c6b5a493827",
        name: "certbot-renew",
        image: "docker.io/certbot/certbot:v3.0.1",
        state: "exited",
        status: "Exited (0) 2 days ago",
        minutes: 2880,
        exit_code: 0,
        oom: false,
        health: None,
        restarts: 0,
        ports: &[],
        unit: None,
        cpu_permille: 0,
        mem_mib: 0,
    },
];

fn rfc3339(minutes_ago: i64) -> String {
    (Utc::now() - ChronoDuration::minutes(minutes_ago)).to_rfc3339_opts(SecondsFormat::Nanos, true)
}

fn summary(c: &Fake) -> Value {
    let mut labels = serde_json::Map::new();
    if let Some(u) = c.unit {
        labels.insert("PODMAN_SYSTEMD_UNIT".into(), json!(u));
    }
    labels.insert(
        "org.opencontainers.image.source".into(),
        json!("https://github.com/example/app"),
    );
    json!({
        "Id": c.id,
        "Names": [format!("/{}", c.name)],
        "Image": c.image,
        "ImageID": format!("sha256:{}", &c.id[..64]),
        "Command": "",
        "Created": (Utc::now() - ChronoDuration::days(12)).timestamp(),
        "State": c.state,
        "Status": c.status,
        "Ports": c.ports.iter().map(|(h, p)| json!({"IP": "127.0.0.1", "PrivatePort": p, "PublicPort": h, "Type": "tcp"})).collect::<Vec<_>>(),
        "Labels": labels,
    })
}

fn inspect(c: &Fake) -> Value {
    let running = c.state == "running";
    json!({
        "Id": c.id,
        "Name": format!("/{}", c.name),
        "Image": format!("sha256:{}", &c.id[..64]),
        "RestartCount": c.restarts,
        "Created": rfc3339(60 * 24 * 12),
        "State": {
            "Status": c.state,
            "Running": running,
            "Paused": false,
            "Restarting": false,
            "OOMKilled": c.oom,
            "Dead": false,
            "Pid": if running { 4000 } else { 0 },
            "ExitCode": c.exit_code,
            "Error": "",
            "StartedAt": if running { rfc3339(c.minutes) } else { rfc3339(c.minutes + 30) },
            "FinishedAt": if running { "0001-01-01T00:00:00Z".to_string() } else { rfc3339(c.minutes) },
            "Health": c.health.map(|(s, f)| json!({"Status": s, "FailingStreak": f, "Log": []})),
        },
        "Config": { "Image": c.image, "Labels": summary(c)["Labels"].clone() },
    })
}

fn stats(c: &Fake) -> Value {
    // CPU-Anteil = Δcontainer / Δsystem × Kerne. Mit 8 Kernen und Δsystem = 8e9 ergibt
    // Δcontainer = permille × 1e6 genau permille/10 Prozent.
    let delta = c.cpu_permille * 1_000_000;
    json!({
        "read": rfc3339(0),
        "name": format!("/{}", c.name),
        "id": c.id,
        "cpu_stats": { "cpu_usage": { "total_usage": 900_000_000_000u64 + delta }, "system_cpu_usage": 80_000_000_000u64 + 8_000_000_000, "online_cpus": 8 },
        "precpu_stats": { "cpu_usage": { "total_usage": 900_000_000_000u64 }, "system_cpu_usage": 80_000_000_000u64, "online_cpus": 8 },
        "memory_stats": { "usage": (c.mem_mib + 12) * 1024 * 1024, "limit": 2048u64 * 1024 * 1024, "stats": { "inactive_file": 12u64 * 1024 * 1024 } },
    })
}

const LOG_LINES: [(u8, &str); 8] = [
    (1, "level=info msg=\"listening\" addr=0.0.0.0:8080"),
    (1, "GET /api/health 200 1.2ms"),
    (1, "GET /api/items?page=2 200 18.4ms"),
    (
        2,
        "level=warn msg=\"slow query\" duration=812ms query=\"SELECT * FROM items WHERE owner_id = $1 ORDER BY created_at DESC\"",
    ),
    (1, "POST /api/login 204 41.0ms"),
    (
        2,
        "level=error msg=\"upstream timeout\" upstream=127.0.0.1:5432 err=\"context deadline exceeded\"",
    ),
    (1, "GET /static/app.4f9c1a.js 304 0.3ms"),
    (1, "level=info msg=\"cache warmed\" entries=18234"),
];

/// Docker-Multiplex-Frame: Kopf mit Strom (1 stdout, 2 stderr) und Länge, dann die Zeile.
fn frame(stream: u8, ts_minutes_ago_secs: i64, line: &str) -> Bytes {
    let ts = (Utc::now() - ChronoDuration::seconds(ts_minutes_ago_secs))
        .to_rfc3339_opts(SecondsFormat::Nanos, true);
    let payload = format!("{ts} {line}\n");
    let mut out = Vec::with_capacity(8 + payload.len());
    out.extend_from_slice(&[stream, 0, 0, 0]);
    out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    out.extend_from_slice(payload.as_bytes());
    Bytes::from(out)
}

fn logs(follow: bool, tail: usize) -> Response {
    let backlog: Vec<Bytes> = (0..tail.min(400))
        .rev()
        .map(|i| {
            let (s, l) = LOG_LINES[i % LOG_LINES.len()];
            frame(s, (i as i64 + 1) * 13, l)
        })
        .collect();
    let body = async_stream::stream! {
        for b in backlog {
            yield Ok::<Bytes, Infallible>(b);
        }
        if follow {
            let mut n = 0usize;
            loop {
                tokio::time::sleep(Duration::from_secs(2)).await;
                let (s, l) = LOG_LINES[n % LOG_LINES.len()];
                n += 1;
                yield Ok(frame(s, 0, l));
            }
        }
    };
    let mut res = Body::from_stream(body).into_response();
    res.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/vnd.docker.multiplexed-stream"),
    );
    res
}

fn query_param<'a>(query: &'a str, key: &str) -> Option<&'a str> {
    query.split('&').find_map(|kv| {
        kv.split_once('=')
            .filter(|(k, _)| *k == key)
            .map(|(_, v)| v)
    })
}

async fn handle(req: Request) -> Response {
    let path = req.uri().path().to_string();
    let query = req.uri().query().unwrap_or("").to_string();
    // bollard stellt die API-Version voran: /v1.47/containers/json
    let path = match path.strip_prefix("/v") {
        Some(rest) if rest.starts_with(|c: char| c.is_ascii_digit()) => rest
            .split_once('/')
            .map(|(_, p)| format!("/{p}"))
            .unwrap_or_default(),
        _ => path,
    };
    let segs: Vec<&str> = path.trim_matches('/').split('/').collect();
    let find = |key: &str| {
        CONTAINERS
            .iter()
            .find(|c| c.id == key || c.id.starts_with(key) || c.name == key)
    };
    let not_found = || {
        (
            StatusCode::NOT_FOUND,
            axum::Json(json!({"message": "no such container"})),
        )
            .into_response()
    };

    match (req.method().clone(), segs.as_slice()) {
        (Method::GET | Method::HEAD, ["_ping"]) => "OK".into_response(),
        (Method::GET, ["version"]) => axum::Json(json!({
            "Platform": {"Name": "Podman Engine"},
            "Components": [{"Name": "Podman Engine", "Version": "5.2.2", "Details": {}}],
            "Version": "5.2.2",
            "ApiVersion": "1.41",
            "MinAPIVersion": "1.24",
            "Os": "linux",
            "Arch": "amd64",
            "KernelVersion": "5.14.0-503.14.1.el9_5.x86_64",
        }))
        .into_response(),
        (Method::GET, ["containers", "json"]) => {
            // filters={"id":["..."]} (URL-kodiert); einfacher Abgleich reicht hier.
            let filter = query_param(&query, "filters").map(|f| {
                f.replace("%22", "\"")
                    .replace("%5B", "[")
                    .replace("%5D", "]")
                    .replace("%7B", "{")
                    .replace("%7D", "}")
                    .replace("%3A", ":")
                    .replace("%2C", ",")
            });
            let list: Vec<Value> = CONTAINERS
                .iter()
                .filter(|c| {
                    filter
                        .as_deref()
                        .is_none_or(|f| !f.contains("\"id\"") || f.contains(c.id))
                })
                .map(summary)
                .collect();
            axum::Json(list).into_response()
        }
        (Method::GET, ["containers", id, "json"]) => find(id)
            .map(|c| axum::Json(inspect(c)).into_response())
            .unwrap_or_else(not_found),
        (Method::GET, ["containers", id, "stats"]) => find(id)
            .map(|c| axum::Json(stats(c)).into_response())
            .unwrap_or_else(not_found),
        (Method::GET, ["containers", id, "logs"]) => {
            if find(id).is_none() {
                return not_found();
            }
            let follow = matches!(query_param(&query, "follow"), Some("true" | "1"));
            let tail = query_param(&query, "tail")
                .and_then(|t| t.parse().ok())
                .unwrap_or(100);
            logs(follow, tail)
        }
        (Method::POST, ["containers", id, "start" | "stop" | "restart"]) => {
            if find(id).is_none() {
                return not_found();
            }
            StatusCode::NO_CONTENT.into_response()
        }
        _ => (
            StatusCode::NOT_FOUND,
            axum::Json(json!({"message": format!("fake docker api: {path} not implemented")})),
        )
            .into_response(),
    }
}
