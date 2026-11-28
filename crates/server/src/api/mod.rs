//! REST- und SSE-API unter `/api/v1`.

use axum::Router;
use axum::extract::DefaultBodyLimit;
use axum::routing::{delete, get, post, put};
use serde::Deserialize;

use crate::error::{ApiError, ApiResult};
use crate::state::AppState;

mod alerts;
mod audit;
mod auth;
mod caddy;
mod containers;
mod drift;
mod export;
mod files;
mod heartbeats;
mod host;
mod live;
mod quadlets;
mod relay;
mod system;
mod systemd;
mod tls;
mod users;

pub(crate) use caddy::sync_host as caddy_sync_host;
pub(crate) use files::{delete_file as delete_drop_file, public_download_routes};

/// Standardgröße für JSON-Bodys. Caddyfiles und Quadlets haben eigene Limits.
const JSON_LIMIT: usize = 4 * 1024 * 1024;

pub fn router(app: &AppState) -> Router<AppState> {
    let upload_limit = usize::try_from(app.cfg.max_upload_bytes())
        .unwrap_or(usize::MAX)
        .saturating_add(64 * 1024);

    let api = Router::new()
        // Anmeldung und eigenes Konto
        .route("/auth/login", post(auth::login))
        .route("/auth/logout", post(auth::logout))
        .route("/auth/me", get(auth::me))
        .route("/auth/password", post(auth::change_password))
        .route("/auth/sessions", get(auth::list_sessions))
        .route("/auth/sessions/{id}", delete(auth::revoke_session))
        // Benutzer und Tokens
        .route("/users", get(users::list).post(users::create))
        .route("/users/{id}", put(users::update).delete(users::remove))
        .route("/users/{id}/password", post(users::reset_password))
        .route("/tokens", get(users::list_tokens).post(users::create_token))
        .route("/tokens/{id}", delete(users::revoke_token))
        // System
        .route("/system/status", get(system::status))
        .route("/overview", get(system::overview))
        .route(
            "/settings",
            get(system::get_settings).put(system::put_settings),
        )
        .route("/stream/live", get(live::stream))
        // Host
        .route("/host/info", get(host::info))
        .route("/host/metrics", get(host::metrics))
        .route("/host/metrics/history", get(host::metrics_history))
        .route("/host/ports", get(host::ports))
        .route("/host/updates", get(host::updates))
        .route("/host/updates/check", post(host::check_updates))
        .route("/host/reboot", get(host::reboot))
        .route("/host/firewall", get(host::firewall))
        .route("/host/selinux", get(host::selinux))
        .route("/host/sessions", get(host::sessions))
        .route("/host/failed-logins", get(host::failed_logins))
        // Systemd
        .route("/systemd/units", get(systemd::list_units))
        .route("/systemd/units/{name}", get(systemd::unit_status))
        .route("/systemd/units/{name}/{action}", post(systemd::unit_action))
        .route(
            "/systemd/managed",
            get(systemd::list_managed).post(systemd::add_managed),
        )
        .route("/systemd/managed/order", put(systemd::reorder_managed))
        .route(
            "/systemd/managed/{id}",
            put(systemd::update_managed).delete(systemd::remove_managed),
        )
        .route("/systemd/journal", get(systemd::journal))
        .route("/systemd/journal/stream", get(systemd::journal_stream))
        .route("/systemd/daemon-reload", post(systemd::daemon_reload))
        // Container
        .route("/containers", get(containers::list))
        .route("/containers/{id}", get(containers::detail))
        .route("/containers/{id}/logs", get(containers::logs))
        .route("/containers/{id}/logs/stream", get(containers::logs_stream))
        .route("/containers/{id}/{action}", post(containers::action))
        // Quadlets
        .route("/quadlets", get(quadlets::list))
        .route(
            "/quadlets/{name}",
            get(quadlets::read)
                .put(quadlets::write)
                .delete(quadlets::remove),
        )
        // Caddy
        .route("/caddy/status", get(caddy::status))
        .route("/caddy/config", get(caddy::config))
        .route("/caddy/validate", post(caddy::validate))
        .route("/caddy/apply", post(caddy::apply))
        .route("/caddy/snapshots", get(caddy::list_snapshots))
        .route("/caddy/snapshots/{id}", get(caddy::snapshot))
        .route("/caddy/snapshots/{id}/rollback", post(caddy::rollback))
        .route("/caddy/certificates", get(caddy::certificates))
        .route(
            "/caddy/routes",
            get(caddy::list_routes).post(caddy::create_route),
        )
        .route(
            "/caddy/routes/{id}",
            put(caddy::update_route).delete(caddy::delete_route),
        )
        .route("/caddy/routes/preview", post(caddy::preview_routes))
        .route("/caddy/routes/apply", post(caddy::apply_routes))
        .route("/caddy/upstream-suggestions", get(caddy::suggestions))
        // Heartbeats
        .route(
            "/heartbeats",
            get(heartbeats::list).post(heartbeats::create),
        )
        .route(
            "/heartbeats/{id}",
            get(heartbeats::detail)
                .put(heartbeats::update)
                .delete(heartbeats::remove),
        )
        .route("/heartbeats/{id}/pings", get(heartbeats::pings))
        .route("/heartbeats/{id}/pause", post(heartbeats::pause))
        .route("/heartbeats/{id}/resume", post(heartbeats::resume))
        // TLS-Radar
        .route("/tls", get(tls::list).post(tls::create))
        .route(
            "/tls/{id}",
            get(tls::detail).put(tls::update).delete(tls::remove),
        )
        .route("/tls/{id}/check", post(tls::check_now))
        // Config-Drift
        .route("/drift", get(drift::list).post(drift::create))
        .route(
            "/drift/{id}",
            get(drift::detail).put(drift::update).delete(drift::remove),
        )
        .route("/drift/{id}/revisions", get(drift::revisions))
        .route("/drift/{id}/revisions/{rev}", get(drift::revision))
        .route("/drift/{id}/baseline", post(drift::accept_baseline))
        .route("/drift/{id}/check", post(drift::check_now))
        // File-Drop
        .route(
            "/files",
            get(files::list)
                .post(files::upload)
                .layer(DefaultBodyLimit::max(upload_limit)),
        )
        .route("/files/{id}", delete(files::remove))
        // Webhook-Relay
        .route(
            "/relay/sources",
            get(relay::list_sources).post(relay::create_source),
        )
        .route(
            "/relay/sources/{id}",
            put(relay::update_source).delete(relay::delete_source),
        )
        .route("/relay/sources/{id}/rotate", post(relay::rotate_source))
        .route(
            "/relay/targets",
            get(relay::list_targets).post(relay::create_target),
        )
        .route(
            "/relay/targets/{id}",
            put(relay::update_target).delete(relay::delete_target),
        )
        .route("/relay/targets/{id}/test", post(relay::test_target))
        .route(
            "/relay/routes",
            get(relay::list_routes).post(relay::create_route),
        )
        .route("/relay/routes/{id}", delete(relay::delete_route))
        .route("/relay/events", get(relay::list_events))
        .route("/relay/events/{id}", get(relay::event_detail))
        .route("/relay/deliveries/{id}/retry", post(relay::retry_delivery))
        // Alerts
        .route("/alerts", get(alerts::list))
        .route("/alerts/{id}", get(alerts::detail))
        .route("/alerts/{id}/ack", post(alerts::acknowledge))
        .route(
            "/alert-rules",
            get(alerts::list_rules).post(alerts::create_rule),
        )
        .route(
            "/alert-rules/{id}",
            put(alerts::update_rule).delete(alerts::delete_rule),
        )
        // Export für Dashboards (Kalzit, Grafana, Prometheus)
        .route("/export/summary", get(export::summary))
        .route("/export/metrics", get(export::metrics))
        .route("/export/disks", get(export::disks))
        .route("/export/containers", get(export::containers))
        .route("/export/heartbeats", get(export::heartbeats))
        .route("/export/tls", get(export::tls))
        .route("/export/alerts", get(export::alerts))
        .route("/export/drift", get(export::drift))
        .route("/export/updates", get(export::updates))
        .route("/export/prometheus", get(export::prometheus))
        // Audit
        .route("/audit", get(audit::list))
        .route("/audit/verify", get(audit::verify))
        .route("/audit/export", get(audit::export))
        .layer(DefaultBodyLimit::max(JSON_LIMIT));

    // Öffentlich erreichbare Endpunkte ohne Sitzung (eigene Geheimnisse in der URL bzw. im Header).
    let public = Router::new()
        .route(
            "/ping/{uuid}",
            get(heartbeats::ping_success).post(heartbeats::ping_success),
        )
        .route(
            "/ping/{uuid}/{kind}",
            get(heartbeats::ping_kind).post(heartbeats::ping_kind),
        )
        .route("/events/{slug}", post(relay::inbound))
        .layer(DefaultBodyLimit::max(256 * 1024));

    Router::new().nest("/api/v1", api.merge(public))
}

/// Seitenweise Abfrage nach absteigender ID.
#[derive(Debug, Deserialize)]
pub struct Page {
    pub limit: Option<i64>,
    pub before_id: Option<i64>,
}

impl Page {
    pub fn limit(&self, default: i64, max: i64) -> i64 {
        self.limit.unwrap_or(default).clamp(1, max)
    }

    pub fn before(&self) -> i64 {
        self.before_id.unwrap_or(i64::MAX)
    }
}

/// Verändernde Host-Aktionen sind im Nur-lesen-Betrieb gesperrt.
pub fn ensure_writable(app: &AppState) -> ApiResult<()> {
    if app.cfg.read_only {
        Err(ApiError::ReadOnly)
    } else {
        Ok(())
    }
}

/// Basis-URL für Links (Ping-URLs, Kurzlinks).
pub fn base_url(app: &AppState, headers: &axum::http::HeaderMap) -> String {
    if !app.cfg.public_url.is_empty() {
        return app.cfg.public_url.trim_end_matches('/').to_string();
    }
    let host = headers
        .get(axum::http::header::HOST)
        .and_then(|h| h.to_str().ok())
        .filter(|h| {
            h.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':' | '[' | ']'))
        })
        .unwrap_or("localhost");
    let proto = if app.cfg.trust_proxy {
        headers
            .get("x-forwarded-proto")
            .and_then(|h| h.to_str().ok())
            .filter(|p| *p == "https" || *p == "http")
            .unwrap_or("http")
    } else {
        "http"
    };
    format!("{proto}://{host}")
}

/// Wahrheitswert aus der Datenbank.
pub fn b(v: i64) -> bool {
    v != 0
}
