//! opspulse-agent: Einstiegspunkt.

use std::path::PathBuf;

use anyhow::Context;
use clap::Parser;
use opspulse_agent::config::{Config, DEFAULT_CONFIG_PATH};
use opspulse_agent::server::Server;
use tokio::signal::unix::{SignalKind, signal};
use tokio::sync::watch;
use tracing_subscriber::EnvFilter;

#[derive(Debug, Parser)]
#[command(
    name = "opspulse-agent",
    version,
    about = "Privileged host agent for OpsPulse"
)]
struct Cli {
    /// Pfad der Konfigurationsdatei.
    #[arg(long, env = "OPSPULSE_AGENT_CONFIG", default_value = DEFAULT_CONFIG_PATH)]
    config: PathBuf,
    /// Konfiguration prüfen und beenden.
    #[arg(long)]
    check_config: bool,
    /// Logformat: `json` (Standard, fürs Journal) oder `text`.
    #[arg(long, env = "OPSPULSE_AGENT_LOG_FORMAT", default_value = "json")]
    log_format: String,
}

fn init_logging(format: &str) {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    let builder = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr);
    if format == "text" {
        builder.init();
    } else {
        builder.json().init();
    }
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    init_logging(&cli.log_format);

    let cfg =
        Config::load(&cli.config).with_context(|| format!("loading {}", cli.config.display()))?;
    if cli.check_config {
        println!("configuration {} is valid", cli.config.display());
        return Ok(());
    }
    tracing::info!(
        version = env!("CARGO_PKG_VERSION"),
        protocol = opspulse_shared::PROTOCOL_VERSION,
        socket = %cfg.socket_path.display(),
        allow_mutations = cfg.allow_mutations,
        "starting opspulse-agent"
    );

    let server = Server::bind(cfg)
        .await
        .context("starting the socket server")?;

    let (stop_tx, stop_rx) = watch::channel(false);
    let mut term = signal(SignalKind::terminate()).context("installing SIGTERM handler")?;
    let mut int = signal(SignalKind::interrupt()).context("installing SIGINT handler")?;
    tokio::spawn(async move {
        tokio::select! {
            _ = term.recv() => tracing::info!("received SIGTERM, shutting down"),
            _ = int.recv() => tracing::info!("received SIGINT, shutting down"),
        }
        let _ = stop_tx.send(true);
    });

    server.run(stop_rx).await;
    tracing::info!("opspulse-agent stopped");
    Ok(())
}
