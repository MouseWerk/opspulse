//! Globaler SSE-Stream: Telemetrie, Alerts, Heartbeats, Container.

use std::convert::Infallible;
use std::time::Duration;

use axum::extract::State;
use axum::response::sse::{Event, KeepAlive, Sse};
use futures::Stream;
use tokio::sync::broadcast::error::RecvError;

use crate::auth::CurrentUser;
use crate::state::AppState;

pub async fn stream(
    State(app): State<AppState>,
    _user: CurrentUser,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let mut rx = app.live.subscribe();
    let initial = app.cache.metrics.read().await.clone();
    let s = async_stream::stream! {
        yield Ok(Event::default().event("hello").data("{}"));
        if let Some(m) = initial {
            if let Ok(ev) = Event::default().event("metrics").json_data(&m) {
                yield Ok(ev);
            }
        }
        loop {
            match rx.recv().await {
                Ok(ev) => {
                    let name = match &ev {
                        crate::state::LiveEvent::Metrics(_) => "metrics",
                        crate::state::LiveEvent::AlertChanged { .. } => "alert",
                        crate::state::LiveEvent::HeartbeatPing { .. } => "heartbeat_ping",
                        crate::state::LiveEvent::HeartbeatStatus { .. } => "heartbeat_status",
                        crate::state::LiveEvent::ContainersChanged => "containers",
                        crate::state::LiveEvent::AgentStatus { .. } => "agent",
                    };
                    let payload = match &ev {
                        crate::state::LiveEvent::Metrics(m) => serde_json::to_value(m),
                        other => serde_json::to_value(other).map(|v| v["data"].clone()),
                    };
                    if let Ok(p) = payload {
                        if let Ok(e) = Event::default().event(name).json_data(p) {
                            yield Ok(e);
                        }
                    }
                }
                Err(RecvError::Lagged(n)) => {
                    yield Ok(Event::default().event("lagged").data(n.to_string()));
                }
                Err(RecvError::Closed) => break,
            }
        }
    };
    Sse::new(s).keep_alive(KeepAlive::new().interval(Duration::from_secs(20)))
}
