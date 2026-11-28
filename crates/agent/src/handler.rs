//! Verteilung der Anfragen auf die Fachmodule.

use std::sync::Arc;
use std::time::Duration;

use opspulse_shared::model::drift::MAX_HASH_PATHS;
use opspulse_shared::model::host::DistroFamily;
use opspulse_shared::{AgentError, AgentRequest, AgentResponse, PROTOCOL_VERSION};
use tokio::sync::Mutex;

use crate::config::{Config, ConfigError, Policy};
use crate::error::{Error, Result};
use crate::{
    caddy, drift, firewall, host, journal, packages, ports, quadlet, selinux, sessions, systemd,
};

/// Zustand, den alle Verbindungen teilen.
pub struct Agent {
    pub cfg: Arc<Config>,
    pub policy: Arc<Policy>,
    /// Verändernde Dateioperationen (Caddyfile, Quadlets) laufen nacheinander,
    /// damit die optimistische Sperre nicht zwischen Prüfung und Schreiben bricht.
    mutation_lock: Mutex<()>,
}

impl Agent {
    pub fn new(cfg: Config) -> std::result::Result<Self, ConfigError> {
        let policy = Policy::new(&cfg)?;
        Ok(Self {
            cfg: Arc::new(cfg),
            policy: Arc::new(policy),
            mutation_lock: Mutex::new(()),
        })
    }

    /// Prüft, was sich vor der Ausführung prüfen lässt: Grenzen der
    /// Anfrage und die Sperre für verändernde Aufrufe.
    pub fn check(&self, req: &AgentRequest) -> Result<()> {
        match req {
            AgentRequest::JournalQuery(q) | AgentRequest::JournalFollow(q) => {
                q.check_limits().map_err(Error::InvalidRequest)?;
            }
            AgentRequest::HashFiles { paths }
                if paths.is_empty() || paths.len() > MAX_HASH_PATHS =>
            {
                return Err(Error::invalid(format!(
                    "paths must contain between 1 and {MAX_HASH_PATHS} entries"
                )));
            }
            _ => {}
        }
        if req.is_mutating() && !self.cfg.allow_mutations {
            return Err(Error::forbidden(format!(
                "`{}` changes the host, but this agent runs read-only (allow_mutations = false in the agent configuration)",
                req.method()
            )));
        }
        Ok(())
    }

    /// Gesamtdauer, die eine Anfrage höchstens braucht.
    pub fn timeout_for(&self, req: &AgentRequest) -> Duration {
        let l = &self.cfg.limits;
        match req {
            AgentRequest::UpdateCheck {
                refresh_metadata: true,
            } => l.long_command_timeout() + l.request_timeout(),
            _ => l.request_timeout(),
        }
    }

    /// Führt eine einfache (nicht streamende) Anfrage aus.
    pub async fn handle(
        &self,
        req: AgentRequest,
    ) -> std::result::Result<AgentResponse, AgentError> {
        self.check(&req)?;
        let timeout = self.timeout_for(&req);
        match tokio::time::timeout(timeout, self.dispatch(req)).await {
            Ok(r) => r.map_err(AgentError::from),
            Err(_) => Err(Error::Timeout(format!(
                "the request did not finish within {}s",
                timeout.as_secs()
            ))
            .into()),
        }
    }

    async fn dispatch(&self, req: AgentRequest) -> Result<AgentResponse> {
        let cfg = &*self.cfg;
        let policy = &*self.policy;
        Ok(match req {
            AgentRequest::Ping => AgentResponse::Pong {
                agent_version: host::AGENT_VERSION.into(),
                protocol_version: PROTOCOL_VERSION,
            },
            AgentRequest::HostInfo => AgentResponse::HostInfo(host::host_info(cfg).await?),
            AgentRequest::HostMetrics => AgentResponse::HostMetrics(host::host_metrics().await?),
            AgentRequest::ListeningPorts => {
                AgentResponse::ListeningPorts(ports::listening_ports().await?)
            }

            AgentRequest::ListUnits(p) => {
                AgentResponse::Units(systemd::list_units(cfg, policy, &p).await?)
            }
            AgentRequest::UnitStatus { scope, unit } => {
                AgentResponse::UnitStatus(systemd::unit_status(cfg, policy, scope, &unit).await?)
            }
            AgentRequest::UnitAction {
                scope,
                unit,
                action,
            } => AgentResponse::UnitActionStarted(
                systemd::unit_action(cfg, policy, scope, unit, action).await?,
            ),
            AgentRequest::DaemonReload { scope } => {
                systemd::daemon_reload(cfg, policy, &scope).await?;
                AgentResponse::Done
            }

            AgentRequest::JournalQuery(q) => {
                AgentResponse::Journal(journal::query(cfg, policy, &q).await?)
            }
            AgentRequest::JournalFollow(_) => {
                return Err(Error::invalid(
                    "journal_follow is a stream and cannot be answered with a single reply",
                ));
            }

            AgentRequest::CaddyStatus => {
                AgentResponse::CaddyStatus(caddy::status(cfg, policy).await?)
            }
            AgentRequest::CaddyReadConfig => {
                AgentResponse::CaddyConfig(caddy::read_config(cfg).await?)
            }
            AgentRequest::CaddyValidate { caddyfile } => {
                AgentResponse::CaddyValidation(caddy::validate(cfg, &caddyfile).await?)
            }
            AgentRequest::CaddyApply {
                caddyfile,
                expected_current_sha256,
            } => {
                let _guard = self.mutation_lock.lock().await;
                AgentResponse::CaddyApplied(
                    caddy::apply(cfg, caddyfile, expected_current_sha256).await?,
                )
            }
            AgentRequest::CaddyCertificates => {
                AgentResponse::CaddyCertificates(caddy::certificates(cfg).await?)
            }

            AgentRequest::UpdateCheck { refresh_metadata } => {
                AgentResponse::Updates(packages::update_check(cfg, refresh_metadata).await?)
            }
            AgentRequest::RebootStatus => {
                AgentResponse::Reboot(packages::reboot_status(cfg).await?)
            }

            AgentRequest::FirewallStatus => AgentResponse::Firewall(firewall::report(cfg).await?),
            AgentRequest::SelinuxStatus => AgentResponse::Selinux(selinux::status(cfg).await?),
            AgentRequest::ActiveSessions => {
                AgentResponse::Sessions(sessions::active_sessions().await?)
            }
            AgentRequest::FailedLogins { since, limit } => {
                let family: DistroFamily = host::family();
                AgentResponse::FailedLogins(
                    sessions::failed_logins(cfg, family, since, limit).await?,
                )
            }

            AgentRequest::ListQuadlets { scope } => {
                AgentResponse::Quadlets(quadlet::list(cfg, policy, &scope).await?)
            }
            AgentRequest::ReadQuadlet { scope, name } => {
                AgentResponse::Quadlet(quadlet::read(policy, &scope, name).await?)
            }
            AgentRequest::WriteQuadlet {
                scope,
                name,
                content,
                expected_sha256,
                daemon_reload,
            } => {
                let _guard = self.mutation_lock.lock().await;
                AgentResponse::QuadletWritten(
                    quadlet::write(
                        cfg,
                        policy,
                        &scope,
                        name,
                        content,
                        expected_sha256,
                        daemon_reload,
                    )
                    .await?,
                )
            }
            AgentRequest::DeleteQuadlet {
                scope,
                name,
                expected_sha256,
                daemon_reload,
            } => {
                let _guard = self.mutation_lock.lock().await;
                quadlet::delete(cfg, policy, &scope, name, expected_sha256, daemon_reload).await?;
                AgentResponse::Done
            }

            AgentRequest::HashFiles { paths } => AgentResponse::FileHashes(
                drift::hash_files(self.policy.clone(), paths, cfg.limits.max_hash_file_bytes)
                    .await?,
            ),
            AgentRequest::ReadFile { path, max_bytes } => AgentResponse::FileContent(
                drift::read_file(
                    self.policy.clone(),
                    path,
                    max_bytes,
                    cfg.limits.max_hash_file_bytes,
                )
                .await?,
            ),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use opspulse_shared::AgentErrorCode;
    use opspulse_shared::model::systemd::UnitAction;
    use opspulse_shared::names::{Scope, UnitName};

    fn agent(allow: bool) -> Agent {
        Agent::new(Config {
            allow_mutations: allow,
            unit_allowlist: vec!["caddy.service".into()],
            ..Config::default()
        })
        .unwrap()
    }

    #[tokio::test]
    async fn read_only_agent_refuses_every_mutation() {
        let a = agent(false);
        let unit = UnitName::parse("caddy.service").unwrap();
        let reqs = [
            AgentRequest::UnitAction {
                scope: Scope::System,
                unit,
                action: UnitAction::Restart,
            },
            AgentRequest::DaemonReload {
                scope: Scope::System,
            },
            AgentRequest::CaddyApply {
                caddyfile: String::new(),
                expected_current_sha256: None,
            },
            AgentRequest::WriteQuadlet {
                scope: Scope::System,
                name: opspulse_shared::names::QuadletFileName::parse("a.container").unwrap(),
                content: String::new(),
                expected_sha256: None,
                daemon_reload: false,
            },
            AgentRequest::DeleteQuadlet {
                scope: Scope::System,
                name: opspulse_shared::names::QuadletFileName::parse("a.container").unwrap(),
                expected_sha256: opspulse_shared::names::Sha256Hex::digest("x"),
                daemon_reload: false,
            },
        ];
        for r in reqs {
            assert!(r.is_mutating());
            let err = a.handle(r).await.unwrap_err();
            assert_eq!(err.code, AgentErrorCode::Forbidden);
            assert!(err.message.contains("allow_mutations"));
        }
    }

    #[tokio::test]
    async fn unit_actions_respect_the_allowlist() {
        let a = agent(true);
        let err = a
            .handle(AgentRequest::UnitAction {
                scope: Scope::System,
                unit: UnitName::parse("sshd.service").unwrap(),
                action: UnitAction::Stop,
            })
            .await
            .unwrap_err();
        assert_eq!(err.code, AgentErrorCode::Forbidden);
        assert!(err.message.contains("allowlist"));
    }

    #[tokio::test]
    async fn ping_and_limit_checks() {
        let a = agent(false);
        match a.handle(AgentRequest::Ping).await.unwrap() {
            AgentResponse::Pong {
                protocol_version, ..
            } => assert_eq!(protocol_version, PROTOCOL_VERSION),
            other => panic!("unexpected {other:?}"),
        }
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
        let err = a.handle(AgentRequest::JournalQuery(q)).await.unwrap_err();
        assert_eq!(err.code, AgentErrorCode::InvalidRequest);
    }
}
