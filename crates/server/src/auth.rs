//! Authentifizierung: Sitzungs-Cookies, API-Tokens, Rollen, CSRF.

use std::net::{IpAddr, SocketAddr};

use axum::extract::{ConnectInfo, FromRequestParts};
use axum::http::request::Parts;
use axum::http::{HeaderMap, Method, header};
use axum_extra::extract::cookie::{Cookie, SameSite};
use serde::{Deserialize, Serialize};

use crate::audit::{Actor, ActorKind};
use crate::crypto::{constant_time_eq, sha256_hex};
use crate::db;
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;

pub const SESSION_COOKIE: &str = "opspulse_session";
pub const CSRF_HEADER: &str = "x-csrf-token";
pub const TOKEN_PREFIX: &str = "ops_";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Viewer,
    Operator,
    Admin,
}

impl Role {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "viewer" => Some(Self::Viewer),
            "operator" => Some(Self::Operator),
            "admin" => Some(Self::Admin),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Viewer => "viewer",
            Self::Operator => "operator",
            Self::Admin => "admin",
        }
    }

    /// Scope eines API-Tokens auf eine Rolle abbilden.
    pub fn from_scope(s: &str) -> Option<Self> {
        match s {
            "read" => Some(Self::Viewer),
            "operate" => Some(Self::Operator),
            "admin" => Some(Self::Admin),
            _ => None,
        }
    }

    pub fn scope(self) -> &'static str {
        match self {
            Self::Viewer => "read",
            Self::Operator => "operate",
            Self::Admin => "admin",
        }
    }
}

#[derive(Debug, Clone)]
pub enum AuthVia {
    Session { session_id: String },
    Token { token_id: i64 },
}

#[derive(Debug, Clone)]
pub struct CurrentUser {
    pub id: i64,
    pub username: String,
    pub display_name: String,
    /// Wirksame Rolle (bei Tokens begrenzt durch den Scope).
    pub role: Role,
    pub via: AuthVia,
    pub ip: Option<String>,
    pub must_change_password: bool,
}

impl CurrentUser {
    pub fn require(&self, min: Role) -> ApiResult<()> {
        if self.role >= min {
            Ok(())
        } else {
            Err(ApiError::Forbidden(format!(
                "this action requires the role '{}'",
                min.as_str()
            )))
        }
    }

    pub fn actor(&self) -> Actor {
        Actor {
            user_id: Some(self.id),
            name: self.username.clone(),
            kind: match self.via {
                AuthVia::Session { .. } => ActorKind::User,
                AuthVia::Token { .. } => ActorKind::ApiToken,
            },
            ip: self.ip.clone(),
        }
    }
}

/// Client-IP aus Verbindung bzw. vertrauenswürdigem Proxy-Header.
pub fn client_ip(parts: &Parts, trust_proxy: bool) -> Option<String> {
    if trust_proxy {
        if let Some(ip) = forwarded_ip(&parts.headers) {
            return Some(ip.to_string());
        }
    }
    parts
        .extensions
        .get::<ConnectInfo<SocketAddr>>()
        .map(|c| c.0.ip().to_string())
}

fn forwarded_ip(headers: &HeaderMap) -> Option<IpAddr> {
    let v = headers.get("x-forwarded-for")?.to_str().ok()?;
    // Der letzte Eintrag stammt vom direkt vorgeschalteten Proxy.
    v.rsplit(',').next()?.trim().parse().ok()
}

fn cookie_value(headers: &HeaderMap, name: &str) -> Option<String> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|c| Cookie::parse(c.trim().to_string()).ok())
        .find(|c| c.name() == name)
        .map(|c| c.value().to_string())
}

#[derive(sqlx::FromRow)]
struct SessionUserRow {
    session_id: String,
    csrf_token: String,
    last_seen_at: String,
    expires_at: String,
    user_id: i64,
    username: String,
    display_name: String,
    role: String,
    is_disabled: i64,
    must_change_password: i64,
}

#[derive(sqlx::FromRow)]
struct TokenUserRow {
    token_id: i64,
    scopes: String,
    expires_at: Option<String>,
    revoked_at: Option<String>,
    last_used_at: Option<String>,
    user_id: i64,
    username: String,
    display_name: String,
    role: String,
    is_disabled: i64,
}

fn older_than_a_minute(ts: Option<&str>) -> bool {
    ts.and_then(db::parse_ts)
        .is_none_or(|t| chrono::Utc::now() - t > chrono::Duration::seconds(60))
}

impl FromRequestParts<AppState> for CurrentUser {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        app: &AppState,
    ) -> Result<Self, Self::Rejection> {
        if let Some(u) = parts.extensions.get::<CurrentUser>() {
            return Ok(u.clone());
        }
        let ip = client_ip(parts, app.cfg.trust_proxy);
        let user = if let Some(token) = bearer(&parts.headers) {
            authenticate_token(app, &token, ip).await?
        } else if let Some(cookie) = cookie_value(&parts.headers, SESSION_COOKIE) {
            authenticate_session(app, &cookie, &parts.method, &parts.headers, ip).await?
        } else {
            return Err(ApiError::Unauthorized);
        };

        // In verschachtelten Routern ist `parts.uri` ohne Präfix; maßgeblich ist der Originalpfad.
        let path = parts
            .extensions
            .get::<axum::extract::OriginalUri>()
            .map(|u| u.0.path().to_string())
            .unwrap_or_else(|| parts.uri.path().to_string());
        if user.must_change_password && !path.starts_with("/api/v1/auth/") {
            return Err(ApiError::PasswordChangeRequired);
        }
        parts.extensions.insert(user.clone());
        Ok(user)
    }
}

fn bearer(headers: &HeaderMap) -> Option<String> {
    let v = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    let token = v
        .strip_prefix("Bearer ")
        .or_else(|| v.strip_prefix("bearer "))?;
    Some(token.trim().to_string())
}

async fn authenticate_token(
    app: &AppState,
    token: &str,
    ip: Option<String>,
) -> ApiResult<CurrentUser> {
    if !token.starts_with(TOKEN_PREFIX) || token.len() > 128 {
        return Err(ApiError::Unauthorized);
    }
    let hash = sha256_hex(token);
    let row: Option<TokenUserRow> = sqlx::query_as(
        "SELECT t.id AS token_id, t.scopes, t.expires_at, t.revoked_at, t.last_used_at,
                u.id AS user_id, u.username, u.display_name, u.role, u.is_disabled
         FROM api_tokens t JOIN users u ON u.id = t.user_id WHERE t.token_hash = ?",
    )
    .bind(&hash)
    .fetch_optional(&app.db)
    .await?;
    let row = row.ok_or(ApiError::Unauthorized)?;
    let now = db::now();
    if row.revoked_at.is_some()
        || row.is_disabled != 0
        || row.expires_at.as_deref().is_some_and(|e| e <= now.as_str())
    {
        return Err(ApiError::Unauthorized);
    }
    let user_role = Role::parse(&row.role).ok_or(ApiError::Unauthorized)?;
    let scopes: Vec<String> = serde_json::from_str(&row.scopes).unwrap_or_default();
    let scope_role = scopes
        .iter()
        .filter_map(|s| Role::from_scope(s))
        .max()
        .unwrap_or(Role::Viewer);
    if older_than_a_minute(row.last_used_at.as_deref()) {
        sqlx::query("UPDATE api_tokens SET last_used_at = ?, last_used_ip = ? WHERE id = ?")
            .bind(&now)
            .bind(&ip)
            .bind(row.token_id)
            .execute(&app.db)
            .await?;
    }
    Ok(CurrentUser {
        id: row.user_id,
        username: row.username,
        display_name: row.display_name,
        role: user_role.min(scope_role),
        via: AuthVia::Token {
            token_id: row.token_id,
        },
        ip,
        // Tokens sind für Automatisierung; die Passwortpflicht gilt nur für Sitzungen.
        must_change_password: false,
    })
}

async fn authenticate_session(
    app: &AppState,
    cookie: &str,
    method: &Method,
    headers: &HeaderMap,
    ip: Option<String>,
) -> ApiResult<CurrentUser> {
    if cookie.len() > 128 {
        return Err(ApiError::Unauthorized);
    }
    let sid = sha256_hex(cookie);
    let row: Option<SessionUserRow> = sqlx::query_as(
        "SELECT s.id AS session_id, s.csrf_token, s.last_seen_at, s.expires_at,
                u.id AS user_id, u.username, u.display_name, u.role, u.is_disabled, u.must_change_password
         FROM sessions s JOIN users u ON u.id = s.user_id WHERE s.id = ?",
    )
    .bind(&sid)
    .fetch_optional(&app.db)
    .await?;
    let row = row.ok_or(ApiError::Unauthorized)?;
    let now = chrono::Utc::now();
    if row.is_disabled != 0 || row.expires_at <= db::ts(now) {
        return Err(ApiError::Unauthorized);
    }

    let safe = matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS);
    if !safe {
        let sent = headers
            .get(CSRF_HEADER)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        if !constant_time_eq(sent.as_bytes(), row.csrf_token.as_bytes()) {
            return Err(ApiError::Forbidden("missing or invalid CSRF token".into()));
        }
    }

    if older_than_a_minute(Some(&row.last_seen_at)) {
        let expires = now + chrono::Duration::hours(app.cfg.session_idle_hours);
        sqlx::query("UPDATE sessions SET last_seen_at = ?, expires_at = ?, ip = ? WHERE id = ?")
            .bind(db::ts(now))
            .bind(db::ts(expires))
            .bind(&ip)
            .bind(&row.session_id)
            .execute(&app.db)
            .await?;
    }

    Ok(CurrentUser {
        id: row.user_id,
        username: row.username,
        display_name: row.display_name,
        role: Role::parse(&row.role).ok_or(ApiError::Unauthorized)?,
        via: AuthVia::Session {
            session_id: row.session_id,
        },
        ip,
        must_change_password: row.must_change_password != 0,
    })
}

/// Baut das Sitzungs-Cookie.
pub fn session_cookie(value: String, secure: bool, max_age_hours: i64) -> Cookie<'static> {
    Cookie::build((SESSION_COOKIE, value))
        .http_only(true)
        .secure(secure)
        .same_site(SameSite::Strict)
        .path("/")
        .max_age(time_duration_hours(max_age_hours))
        .build()
}

pub fn clear_session_cookie(secure: bool) -> Cookie<'static> {
    Cookie::build((SESSION_COOKIE, ""))
        .http_only(true)
        .secure(secure)
        .same_site(SameSite::Strict)
        .path("/")
        .max_age(time_duration_hours(0))
        .build()
}

fn time_duration_hours(h: i64) -> time::Duration {
    time::Duration::hours(h)
}

/// Client-IP als eigener Extractor.
pub struct ClientIp(pub Option<String>);

impl FromRequestParts<AppState> for ClientIp {
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(
        parts: &mut Parts,
        app: &AppState,
    ) -> Result<Self, Self::Rejection> {
        Ok(Self(client_ip(parts, app.cfg.trust_proxy)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roles_order() {
        assert!(Role::Admin > Role::Operator);
        assert!(Role::Operator > Role::Viewer);
        assert_eq!(Role::Admin.min(Role::Viewer), Role::Viewer);
        assert_eq!(Role::from_scope("operate"), Some(Role::Operator));
    }

    #[test]
    fn cookie_parsing() {
        let mut h = HeaderMap::new();
        h.insert(
            header::COOKIE,
            "a=1; opspulse_session=xyz; b=2".parse().unwrap(),
        );
        assert_eq!(cookie_value(&h, SESSION_COOKIE).as_deref(), Some("xyz"));
    }

    #[test]
    fn forwarded_uses_last_hop() {
        let mut h = HeaderMap::new();
        h.insert("x-forwarded-for", "1.2.3.4, 10.0.0.1".parse().unwrap());
        assert_eq!(forwarded_ip(&h), Some("10.0.0.1".parse().unwrap()));
    }
}
