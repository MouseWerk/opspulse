//! Gemeinsamer Anwendungszustand.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;
use tokio::sync::broadcast;

use crate::agent::AgentClient;
use crate::alerts::Alerts;
use crate::audit::Audit;
use crate::config::Config;
use crate::crypto::SecretBox;
use crate::db::Db;
use crate::podman::Podman;

pub type AppState = Arc<App>;

pub struct App {
    pub cfg: Config,
    pub db: Db,
    pub agent: AgentClient,
    pub podman: Option<Podman>,
    pub audit: Audit,
    pub secrets: SecretBox,
    pub live: LiveBus,
    pub limiter: RateLimiter,
    pub http: reqwest::Client,
    pub alerts: Alerts,
    pub cache: HostCache,
    pub started_at: chrono::DateTime<chrono::Utc>,
}

/// Zuletzt gesehene Host-Daten, gepflegt von den Workern.
#[derive(Default)]
pub struct HostCache {
    pub info: tokio::sync::RwLock<Option<opspulse_shared::model::host::HostInfo>>,
    pub metrics: tokio::sync::RwLock<Option<opspulse_shared::model::host::HostMetrics>>,
    pub agent_reachable: std::sync::atomic::AtomicBool,
    pub agent_error: tokio::sync::RwLock<Option<String>>,
}

/// Ereignisse für den globalen SSE-Stream `/api/v1/stream/live`.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", content = "data", rename_all = "snake_case")]
pub enum LiveEvent {
    Metrics(opspulse_shared::model::host::HostMetrics),
    AlertChanged {
        id: i64,
        fingerprint: String,
        state: String,
        severity: String,
        title: String,
    },
    HeartbeatPing {
        id: i64,
        name: String,
        kind: String,
        status: String,
    },
    HeartbeatStatus {
        id: i64,
        name: String,
        status: String,
    },
    ContainersChanged,
    AgentStatus {
        reachable: bool,
    },
}

#[derive(Clone)]
pub struct LiveBus {
    tx: broadcast::Sender<LiveEvent>,
}

impl Default for LiveBus {
    fn default() -> Self {
        let (tx, _) = broadcast::channel(256);
        Self { tx }
    }
}

impl LiveBus {
    pub fn publish(&self, ev: LiveEvent) {
        // Ohne Empfänger ist der Fehler erwartbar und egal.
        let _ = self.tx.send(ev);
    }

    pub fn subscribe(&self) -> broadcast::Receiver<LiveEvent> {
        self.tx.subscribe()
    }

    pub fn has_subscribers(&self) -> bool {
        self.tx.receiver_count() > 0
    }
}

/// Einfacher Sliding-Window-Limiter im Speicher.
#[derive(Default)]
pub struct RateLimiter {
    buckets: Mutex<HashMap<String, VecDeque<Instant>>>,
}

impl RateLimiter {
    /// `true`, wenn der Aufruf erlaubt ist (und zählt ihn).
    pub fn check(&self, key: &str, max: usize, window: Duration) -> bool {
        let now = Instant::now();
        let Ok(mut map) = self.buckets.lock() else {
            return true;
        };
        if map.len() > 10_000 {
            map.retain(|_, q| q.back().is_some_and(|t| now.duration_since(*t) < window));
        }
        let q = map.entry(key.to_string()).or_default();
        while q.front().is_some_and(|t| now.duration_since(*t) >= window) {
            q.pop_front();
        }
        if q.len() >= max {
            return false;
        }
        q.push_back(now);
        true
    }

    pub fn reset(&self, key: &str) {
        if let Ok(mut map) = self.buckets.lock() {
            map.remove(key);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limiter_blocks_after_max() {
        let l = RateLimiter::default();
        for _ in 0..3 {
            assert!(l.check("k", 3, Duration::from_secs(60)));
        }
        assert!(!l.check("k", 3, Duration::from_secs(60)));
        assert!(l.check("other", 3, Duration::from_secs(60)));
        l.reset("k");
        assert!(l.check("k", 3, Duration::from_secs(60)));
    }
}
