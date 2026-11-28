//! Anmeldung, Abmeldung, eigenes Konto, eigene Sitzungen.

use std::time::Duration;

use axum::Json;
use axum::extract::State;
use axum_extra::extract::CookieJar;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::audit::{Actor, ActorKind, Entry, Outcome};
use crate::auth::{AuthVia, ClientIp, CurrentUser, clear_session_cookie, session_cookie};
use crate::crypto::{
    self, check_password_policy, hash_password, random_token, sha256_hex, verify_password,
};
use crate::db;
use crate::error::{ApiError, ApiJson, ApiPath, ApiResult};
use crate::state::AppState;

const MAX_FAILED_LOGINS: i64 = 5;
const LOCKOUT_MINUTES: i64 = 15;

#[derive(Deserialize)]
pub struct LoginRequest {
    username: String,
    password: String,
}

#[derive(Serialize)]
pub struct MeResponse {
    id: i64,
    username: String,
    display_name: String,
    role: &'static str,
    must_change_password: bool,
    /// Nur bei Sitzungen: Wert für den Header `X-CSRF-Token`.
    csrf_token: Option<String>,
    auth: &'static str,
    /// Bei Token-Anmeldung: ID des verwendeten Tokens.
    token_id: Option<i64>,
}

#[derive(sqlx::FromRow)]
struct LoginUser {
    id: i64,
    username: String,
    display_name: String,
    password_hash: Option<String>,
    role: String,
    is_disabled: i64,
    must_change_password: i64,
    failed_login_count: i64,
    locked_until: Option<String>,
}

pub async fn login(
    State(app): State<AppState>,
    ClientIp(ip): ClientIp,
    jar: CookieJar,
    ApiJson(req): ApiJson<LoginRequest>,
) -> ApiResult<(CookieJar, Json<MeResponse>)> {
    let ip_key = format!("login-ip:{}", ip.as_deref().unwrap_or("?"));
    if !app.limiter.check(&ip_key, 20, Duration::from_secs(600)) {
        return Err(ApiError::TooManyRequests);
    }
    let username = req.username.trim();
    if username.is_empty() || username.len() > 64 || req.password.len() > 1024 {
        return Err(ApiError::Unauthorized);
    }

    let user: Option<LoginUser> = sqlx::query_as(
        "SELECT id, username, display_name, password_hash, role, is_disabled, must_change_password,
                failed_login_count, locked_until FROM users WHERE username = ?",
    )
    .bind(username)
    .fetch_optional(&app.db)
    .await?;

    let deny = |actor_name: String, reason: &'static str| {
        let app = app.clone();
        let ip = ip.clone();
        async move {
            let actor = Actor {
                user_id: None,
                name: actor_name,
                kind: ActorKind::User,
                ip,
            };
            let _ = app
                .audit
                .record(
                    &actor,
                    Entry::new("auth.login")
                        .outcome(Outcome::Denied)
                        .meta(json!({ "reason": reason })),
                )
                .await;
        }
    };

    let Some(user) = user else {
        crypto::dummy_verify(&req.password);
        deny(username.to_string(), "unknown_user").await;
        return Err(ApiError::Unauthorized);
    };

    let now = chrono::Utc::now();
    if user
        .locked_until
        .as_deref()
        .and_then(db::parse_ts)
        .is_some_and(|t| t > now)
    {
        crypto::dummy_verify(&req.password);
        deny(user.username.clone(), "locked").await;
        return Err(ApiError::TooManyRequests);
    }

    let ok = user
        .password_hash
        .as_deref()
        .is_some_and(|h| verify_password(&req.password, h));
    if !ok || user.is_disabled != 0 {
        let failed = user.failed_login_count + 1;
        let locked = (failed >= MAX_FAILED_LOGINS)
            .then(|| db::ts(now + chrono::Duration::minutes(LOCKOUT_MINUTES)));
        sqlx::query("UPDATE users SET failed_login_count = ?, locked_until = ? WHERE id = ?")
            .bind(if locked.is_some() { 0 } else { failed })
            .bind(&locked)
            .bind(user.id)
            .execute(&app.db)
            .await?;
        deny(
            user.username.clone(),
            if user.is_disabled != 0 {
                "disabled"
            } else {
                "wrong_password"
            },
        )
        .await;
        return Err(ApiError::Unauthorized);
    }

    let token = random_token();
    let csrf = random_token();
    let expires = now + chrono::Duration::hours(app.cfg.session_idle_hours);
    sqlx::query(
        "INSERT INTO sessions (id, user_id, csrf_token, auth_method, ip, user_agent, expires_at)
         VALUES (?, ?, ?, 'password', ?, NULL, ?)",
    )
    .bind(sha256_hex(&token))
    .bind(user.id)
    .bind(&csrf)
    .bind(&ip)
    .bind(db::ts(expires))
    .execute(&app.db)
    .await?;
    sqlx::query(
        "UPDATE users SET failed_login_count = 0, locked_until = NULL, last_login_at = ? WHERE id = ?",
    )
    .bind(db::ts(now))
    .bind(user.id)
    .execute(&app.db)
    .await?;
    app.limiter.reset(&ip_key);

    let actor = Actor {
        user_id: Some(user.id),
        name: user.username.clone(),
        kind: ActorKind::User,
        ip: ip.clone(),
    };
    app.audit.record(&actor, Entry::new("auth.login")).await?;

    let role = crate::auth::Role::parse(&user.role).ok_or(ApiError::Unauthorized)?;
    let jar = jar.add(session_cookie(
        token,
        app.cfg.cookie_secure,
        app.cfg.session_idle_hours,
    ));
    Ok((
        jar,
        Json(MeResponse {
            id: user.id,
            username: user.username,
            display_name: user.display_name,
            role: role.as_str(),
            must_change_password: user.must_change_password != 0,
            csrf_token: Some(csrf),
            auth: "session",
            token_id: None,
        }),
    ))
}

pub async fn logout(
    State(app): State<AppState>,
    user: CurrentUser,
    jar: CookieJar,
) -> ApiResult<(CookieJar, Json<Value>)> {
    if let AuthVia::Session { session_id } = &user.via {
        sqlx::query("DELETE FROM sessions WHERE id = ?")
            .bind(session_id)
            .execute(&app.db)
            .await?;
        app.audit
            .record(&user.actor(), Entry::new("auth.logout"))
            .await?;
    }
    Ok((
        jar.add(clear_session_cookie(app.cfg.cookie_secure)),
        Json(json!({ "ok": true })),
    ))
}

pub async fn me(State(app): State<AppState>, user: CurrentUser) -> ApiResult<Json<MeResponse>> {
    let csrf = match &user.via {
        AuthVia::Session { session_id } => {
            sqlx::query_scalar("SELECT csrf_token FROM sessions WHERE id = ?")
                .bind(session_id)
                .fetch_optional(&app.db)
                .await?
        }
        AuthVia::Token { .. } => None,
    };
    Ok(Json(MeResponse {
        id: user.id,
        username: user.username,
        display_name: user.display_name,
        role: user.role.as_str(),
        must_change_password: user.must_change_password,
        csrf_token: csrf,
        auth: match user.via {
            AuthVia::Session { .. } => "session",
            AuthVia::Token { .. } => "token",
        },
        token_id: match user.via {
            AuthVia::Token { token_id } => Some(token_id),
            AuthVia::Session { .. } => None,
        },
    }))
}

#[derive(Deserialize)]
pub struct ChangePassword {
    current_password: String,
    new_password: String,
}

pub async fn change_password(
    State(app): State<AppState>,
    user: CurrentUser,
    ApiJson(req): ApiJson<ChangePassword>,
) -> ApiResult<Json<Value>> {
    let AuthVia::Session { session_id } = &user.via else {
        return Err(ApiError::Forbidden(
            "passwords can only be changed in a browser session".into(),
        ));
    };
    let hash: Option<String> = sqlx::query_scalar("SELECT password_hash FROM users WHERE id = ?")
        .bind(user.id)
        .fetch_one(&app.db)
        .await?;
    if !hash
        .as_deref()
        .is_some_and(|h| verify_password(&req.current_password, h))
    {
        app.audit
            .record(
                &user.actor(),
                Entry::new("auth.password_change").outcome(Outcome::Denied),
            )
            .await?;
        return Err(ApiError::validation("Das aktuelle Passwort stimmt nicht."));
    }
    check_password_policy(&req.new_password, &user.username).map_err(ApiError::validation)?;
    if req.new_password == req.current_password {
        return Err(ApiError::validation(
            "Das neue Passwort muss sich vom alten unterscheiden.",
        ));
    }
    let new_hash = hash_password(&req.new_password)?;
    sqlx::query(
        "UPDATE users SET password_hash = ?, must_change_password = 0, updated_at = ? WHERE id = ?",
    )
    .bind(new_hash)
    .bind(db::now())
    .bind(user.id)
    .execute(&app.db)
    .await?;
    // Alle anderen Sitzungen beenden.
    sqlx::query("DELETE FROM sessions WHERE user_id = ? AND id <> ?")
        .bind(user.id)
        .bind(session_id)
        .execute(&app.db)
        .await?;
    app.audit
        .record(&user.actor(), Entry::new("auth.password_change"))
        .await?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Serialize, sqlx::FromRow)]
pub struct SessionRow {
    id: String,
    auth_method: String,
    ip: Option<String>,
    user_agent: Option<String>,
    created_at: String,
    last_seen_at: String,
    expires_at: String,
    #[sqlx(skip)]
    current: bool,
}

pub async fn list_sessions(
    State(app): State<AppState>,
    user: CurrentUser,
) -> ApiResult<Json<Vec<SessionRow>>> {
    let mut rows: Vec<SessionRow> = sqlx::query_as(
        "SELECT id, auth_method, ip, user_agent, created_at, last_seen_at, expires_at
         FROM sessions WHERE user_id = ? AND expires_at > ? ORDER BY last_seen_at DESC",
    )
    .bind(user.id)
    .bind(db::now())
    .fetch_all(&app.db)
    .await?;
    if let AuthVia::Session { session_id } = &user.via {
        for r in &mut rows {
            r.current = &r.id == session_id;
        }
    }
    // Die ID ist der Hash des Cookies; nach außen nur gekürzt zeigen reicht zum Widerrufen nicht,
    // deshalb bleibt sie vollständig, ist aber ohne das Cookie wertlos.
    Ok(Json(rows))
}

pub async fn revoke_session(
    State(app): State<AppState>,
    user: CurrentUser,
    ApiPath(id): ApiPath<String>,
) -> ApiResult<Json<Value>> {
    let n = sqlx::query("DELETE FROM sessions WHERE id = ? AND user_id = ?")
        .bind(&id)
        .bind(user.id)
        .execute(&app.db)
        .await?
        .rows_affected();
    if n == 0 {
        return Err(ApiError::NotFound);
    }
    app.audit
        .record(&user.actor(), Entry::new("auth.session_revoke"))
        .await?;
    Ok(Json(json!({ "ok": true })))
}
