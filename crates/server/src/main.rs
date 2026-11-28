//! opspulse-server: Web-Oberfläche, API und Hintergrund-Worker.

// sqlx-Abfragen liefern an einigen Stellen Tupel mit vielen Spalten; eigene
// Typen dafür brächten keinen Gewinn an Lesbarkeit.
#![allow(clippy::type_complexity)]

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Context;
use axum::Router;
use axum::http::{HeaderName, HeaderValue, header};
use clap::Parser;
use tower_http::compression::CompressionLayer;
use tower_http::request_id::{MakeRequestUuid, PropagateRequestIdLayer, SetRequestIdLayer};
use tower_http::set_header::SetResponseHeaderLayer;
use tower_http::trace::TraceLayer;
use tracing_subscriber::EnvFilter;

mod agent;
mod alerts;
mod api;
mod audit;
mod auth;
mod caddy_routes;
mod config;
mod crypto;
mod db;
mod diff;
mod drift;
mod error;
mod podman;
mod relay;
mod settings;
mod state;
mod tls_check;
mod web;
mod workers;

use config::Config;
use state::{App, AppState};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    // `opspulse-server healthcheck`: für HEALTHCHECK im Container (das Image hat keine Shell und kein curl).
    if std::env::args().nth(1).as_deref() == Some("healthcheck") {
        return healthcheck().await;
    }
    let cfg = Config::parse();
    init_tracing(&cfg.log_format);
    // rustls braucht einen festgelegten Krypto-Provider, bevor irgendein Client baut.
    let _ = rustls::crypto::ring::default_provider().install_default();

    let secret_key = cfg.secret_key_bytes()?;
    tokio::fs::create_dir_all(cfg.files_dir().join("tmp"))
        .await
        .with_context(|| format!("creating {}", cfg.files_dir().display()))?;
    let db = db::connect(&cfg.database_path())
        .await
        .with_context(|| format!("opening database {}", cfg.database_path().display()))?;
    bootstrap_admin(&db, &cfg).await?;

    let podman = if cfg.podman_enabled() {
        match podman::Podman::connect(&cfg.podman_socket) {
            Ok(p) => Some(p),
            Err(e) => {
                tracing::warn!(error = %e, socket = %cfg.podman_socket, "container module disabled");
                None
            }
        }
    } else {
        None
    };

    let live = state::LiveBus::default();
    let http = reqwest::Client::builder()
        .user_agent(concat!("OpsPulse/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(30))
        .build()?;
    let app: AppState = Arc::new(App {
        agent: agent::AgentClient::new(cfg.agent_socket.clone()),
        podman,
        audit: audit::Audit::new(db.clone()),
        secrets: crypto::SecretBox::new(secret_key),
        alerts: alerts::Alerts::new(db.clone(), live.clone()),
        live,
        limiter: state::RateLimiter::default(),
        http,
        cache: state::HostCache::default(),
        started_at: chrono::Utc::now(),
        db,
        cfg,
    });

    let (stop_tx, stop_rx) = tokio::sync::watch::channel(false);
    let workers = workers::spawn_all(app.clone(), stop_rx);

    let router = build_router(app.clone());
    let listener = tokio::net::TcpListener::bind(app.cfg.listen)
        .await
        .with_context(|| format!("binding {}", app.cfg.listen))?;
    tracing::info!(
        listen = %app.cfg.listen,
        read_only = app.cfg.read_only,
        version = env!("CARGO_PKG_VERSION"),
        "opspulse-server started"
    );
    axum::serve(
        listener,
        router.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown_signal())
    .await?;

    let _ = stop_tx.send(true);
    for w in workers {
        let _ = tokio::time::timeout(Duration::from_secs(10), w).await;
    }
    app.db.close().await;
    tracing::info!("opspulse-server stopped");
    Ok(())
}

fn build_router(app: AppState) -> Router {
    let request_id = HeaderName::from_static("x-request-id");
    Router::new()
        .merge(api::router(&app))
        .merge(api::public_download_routes())
        .route("/healthz", axum::routing::get(|| async { "ok" }))
        .fallback(web::serve)
        .with_state(app)
        .layer(CompressionLayer::new())
        .layer(SetResponseHeaderLayer::if_not_present(
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static(web::CSP),
        ))
        .layer(SetResponseHeaderLayer::overriding(
            header::X_CONTENT_TYPE_OPTIONS,
            HeaderValue::from_static("nosniff"),
        ))
        .layer(SetResponseHeaderLayer::overriding(
            header::X_FRAME_OPTIONS,
            HeaderValue::from_static("DENY"),
        ))
        .layer(SetResponseHeaderLayer::overriding(
            header::REFERRER_POLICY,
            HeaderValue::from_static("no-referrer"),
        ))
        .layer(SetResponseHeaderLayer::overriding(
            HeaderName::from_static("permissions-policy"),
            HeaderValue::from_static("camera=(), microphone=(), geolocation=()"),
        ))
        .layer(TraceLayer::new_for_http())
        .layer(PropagateRequestIdLayer::new(request_id.clone()))
        .layer(SetRequestIdLayer::new(request_id, MakeRequestUuid))
}

async fn healthcheck() -> anyhow::Result<()> {
    let listen = std::env::var("OPSPULSE_LISTEN").unwrap_or_else(|_| "0.0.0.0:7480".into());
    let addr: SocketAddr = listen.parse().context("OPSPULSE_LISTEN")?;
    let host = if addr.ip().is_unspecified() {
        if addr.is_ipv4() {
            "127.0.0.1".to_string()
        } else {
            "[::1]".to_string()
        }
    } else if addr.is_ipv6() {
        format!("[{}]", addr.ip())
    } else {
        addr.ip().to_string()
    };
    let url = format!("http://{host}:{}/healthz", addr.port());
    let resp = reqwest::Client::builder()
        .timeout(Duration::from_secs(3))
        .build()?
        .get(&url)
        .send()
        .await
        .with_context(|| format!("GET {url}"))?;
    if resp.status().is_success() {
        Ok(())
    } else {
        anyhow::bail!("{url} answered {}", resp.status())
    }
}

fn init_tracing(format: &str) {
    let filter = EnvFilter::try_from_env("OPSPULSE_LOG")
        .unwrap_or_else(|_| EnvFilter::new("info,tower_http=warn,sqlx=warn"));
    let builder = tracing_subscriber::fmt().with_env_filter(filter);
    if format == "pretty" {
        builder.init();
    } else {
        builder.json().flatten_event(true).init();
    }
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let term = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut s) => {
                s.recv().await;
            }
            Err(_) => std::future::pending::<()>().await,
        }
    };
    #[cfg(not(unix))]
    let term = std::future::pending::<()>();
    tokio::select! {
        _ = ctrl_c => {},
        _ = term => {},
    }
    tracing::info!("shutdown requested");
}

/// Legt den ersten Admin an, wenn es noch keine Benutzer gibt.
async fn bootstrap_admin(db: &db::Db, cfg: &Config) -> anyhow::Result<()> {
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users")
        .fetch_one(db)
        .await?;
    if count > 0 {
        return Ok(());
    }
    let (password, generated) = if cfg.admin_password.is_empty() {
        (crypto::random_base62(20), true)
    } else {
        (cfg.admin_password.clone(), false)
    };
    if !generated {
        crypto::check_password_policy(&password, &cfg.admin_username)
            .map_err(|e| anyhow::anyhow!("OPSPULSE_ADMIN_PASSWORD: {e}"))?;
    }
    sqlx::query(
        "INSERT INTO users (username, display_name, password_hash, role, must_change_password)
         VALUES (?, 'Administrator', ?, 'admin', 1)",
    )
    .bind(&cfg.admin_username)
    .bind(crypto::hash_password(&password)?)
    .execute(db)
    .await?;
    if generated {
        // Absichtlich einmalig im Log: ohne dieses Passwort kommt niemand hinein.
        tracing::warn!(
            username = %cfg.admin_username,
            password = %password,
            "created initial admin account; change the password at first login"
        );
    } else {
        tracing::info!(username = %cfg.admin_username, "created initial admin account");
    }
    Ok(())
}
