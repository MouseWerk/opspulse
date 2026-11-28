//! Benutzerverwaltung (Admin) und API-Tokens.

use axum::Json;
use axum::extract::State;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::audit::Entry;
use crate::auth::{CurrentUser, Role, TOKEN_PREFIX};
use crate::crypto::{check_password_policy, hash_password, random_token, sha256_hex};
use crate::db;
use crate::error::{ApiError, ApiJson, ApiPath, ApiResult};
use crate::state::AppState;

use super::b;

#[derive(Serialize, sqlx::FromRow)]
pub struct UserRow {
    id: i64,
    username: String,
    display_name: String,
    email: Option<String>,
    role: String,
    #[serde(serialize_with = "ser_bool")]
    is_disabled: i64,
    #[serde(serialize_with = "ser_bool")]
    must_change_password: i64,
    locked_until: Option<String>,
    last_login_at: Option<String>,
    created_at: String,
    updated_at: String,
}

pub fn ser_bool<S: serde::Serializer>(v: &i64, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_bool(b(*v))
}

const USER_COLUMNS: &str =
    "id, username, display_name, email, role, is_disabled, must_change_password,
    locked_until, last_login_at, created_at, updated_at";

pub async fn list(State(app): State<AppState>, user: CurrentUser) -> ApiResult<Json<Vec<UserRow>>> {
    user.require(Role::Admin)?;
    let rows = sqlx::query_as(&format!(
        "SELECT {USER_COLUMNS} FROM users ORDER BY username"
    ))
    .fetch_all(&app.db)
    .await?;
    Ok(Json(rows))
}

fn valid_username(u: &str) -> Result<(), ApiError> {
    if u.is_empty()
        || u.len() > 64
        || !u
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '@'))
    {
        return Err(ApiError::validation(
            "Benutzernamen bestehen aus 1 bis 64 Zeichen: Buchstaben, Ziffern, Punkt, Unterstrich, Bindestrich, @.",
        ));
    }
    Ok(())
}

#[derive(Deserialize)]
pub struct CreateUser {
    username: String,
    #[serde(default)]
    display_name: String,
    email: Option<String>,
    role: Role,
    password: String,
    #[serde(default = "yes")]
    must_change_password: bool,
}

fn yes() -> bool {
    true
}

pub async fn create(
    State(app): State<AppState>,
    user: CurrentUser,
    ApiJson(req): ApiJson<CreateUser>,
) -> ApiResult<Json<UserRow>> {
    user.require(Role::Admin)?;
    let username = req.username.trim().to_string();
    valid_username(&username)?;
    check_password_policy(&req.password, &username).map_err(ApiError::validation)?;
    let hash = hash_password(&req.password)?;
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO users (username, display_name, email, password_hash, role, must_change_password)
         VALUES (?, ?, ?, ?, ?, ?) RETURNING id",
    )
    .bind(&username)
    .bind(req.display_name.trim())
    .bind(req.email.as_deref().map(str::trim).filter(|e| !e.is_empty()))
    .bind(hash)
    .bind(req.role.as_str())
    .bind(req.must_change_password)
    .fetch_one(&app.db)
    .await
    .map_err(|e| match &e {
        sqlx::Error::Database(d) if d.is_unique_violation() => {
            ApiError::Conflict("Diesen Benutzernamen gibt es schon.".into())
        }
        _ => e.into(),
    })?;
    app.audit
        .record(
            &user.actor(),
            Entry::new("user.create")
                .target("user", id)
                .meta(json!({ "username": username, "role": req.role.as_str() })),
        )
        .await?;
    fetch(&app, id).await.map(Json)
}

async fn fetch(app: &AppState, id: i64) -> ApiResult<UserRow> {
    sqlx::query_as(&format!("SELECT {USER_COLUMNS} FROM users WHERE id = ?"))
        .bind(id)
        .fetch_optional(&app.db)
        .await?
        .ok_or(ApiError::NotFound)
}

async fn admin_count(app: &AppState) -> ApiResult<i64> {
    Ok(
        sqlx::query_scalar("SELECT COUNT(*) FROM users WHERE role = 'admin' AND is_disabled = 0")
            .fetch_one(&app.db)
            .await?,
    )
}

#[derive(Deserialize)]
pub struct UpdateUser {
    display_name: Option<String>,
    email: Option<Option<String>>,
    role: Option<Role>,
    is_disabled: Option<bool>,
    /// Sperre nach Fehlversuchen aufheben.
    #[serde(default)]
    unlock: bool,
}

pub async fn update(
    State(app): State<AppState>,
    user: CurrentUser,
    ApiPath(id): ApiPath<i64>,
    ApiJson(req): ApiJson<UpdateUser>,
) -> ApiResult<Json<UserRow>> {
    user.require(Role::Admin)?;
    let before = fetch(&app, id).await?;
    let demotes_admin = before.role == "admin"
        && (req.role.is_some_and(|r| r != Role::Admin) || req.is_disabled == Some(true));
    if demotes_admin && before.is_disabled == 0 && admin_count(&app).await? <= 1 {
        return Err(ApiError::Conflict(
            "Der letzte aktive Admin kann nicht herabgestuft oder deaktiviert werden.".into(),
        ));
    }
    sqlx::query(
        "UPDATE users SET
            display_name = COALESCE(?, display_name),
            email = CASE WHEN ? THEN ? ELSE email END,
            role = COALESCE(?, role),
            is_disabled = COALESCE(?, is_disabled),
            failed_login_count = CASE WHEN ? THEN 0 ELSE failed_login_count END,
            locked_until = CASE WHEN ? THEN NULL ELSE locked_until END,
            updated_at = ?
         WHERE id = ?",
    )
    .bind(req.display_name.as_deref().map(str::trim))
    .bind(req.email.is_some())
    .bind(req.email.clone().flatten())
    .bind(req.role.map(Role::as_str))
    .bind(req.is_disabled)
    .bind(req.unlock)
    .bind(req.unlock)
    .bind(db::now())
    .bind(id)
    .execute(&app.db)
    .await?;
    if req.is_disabled == Some(true) {
        sqlx::query("DELETE FROM sessions WHERE user_id = ?")
            .bind(id)
            .execute(&app.db)
            .await?;
    }
    let after = fetch(&app, id).await?;
    app.audit
        .record(
            &user.actor(),
            Entry::new("user.update").target("user", id).change(
                serde_json::to_string_pretty(&before).ok(),
                serde_json::to_string_pretty(&after).ok(),
            ),
        )
        .await?;
    Ok(Json(after))
}

pub async fn remove(
    State(app): State<AppState>,
    user: CurrentUser,
    ApiPath(id): ApiPath<i64>,
) -> ApiResult<Json<Value>> {
    user.require(Role::Admin)?;
    if id == user.id {
        return Err(ApiError::Conflict(
            "Du kannst dein eigenes Konto nicht löschen.".into(),
        ));
    }
    let before = fetch(&app, id).await?;
    if before.role == "admin" && before.is_disabled == 0 && admin_count(&app).await? <= 1 {
        return Err(ApiError::Conflict(
            "Der letzte aktive Admin kann nicht gelöscht werden.".into(),
        ));
    }
    sqlx::query("DELETE FROM users WHERE id = ?")
        .bind(id)
        .execute(&app.db)
        .await?;
    app.audit
        .record(
            &user.actor(),
            Entry::new("user.delete")
                .target("user", id)
                .meta(json!({ "username": before.username })),
        )
        .await?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
pub struct ResetPassword {
    password: String,
}

pub async fn reset_password(
    State(app): State<AppState>,
    user: CurrentUser,
    ApiPath(id): ApiPath<i64>,
    ApiJson(req): ApiJson<ResetPassword>,
) -> ApiResult<Json<Value>> {
    user.require(Role::Admin)?;
    let target = fetch(&app, id).await?;
    check_password_policy(&req.password, &target.username).map_err(ApiError::validation)?;
    sqlx::query(
        "UPDATE users SET password_hash = ?, must_change_password = 1, failed_login_count = 0,
            locked_until = NULL, updated_at = ? WHERE id = ?",
    )
    .bind(hash_password(&req.password)?)
    .bind(db::now())
    .bind(id)
    .execute(&app.db)
    .await?;
    sqlx::query("DELETE FROM sessions WHERE user_id = ?")
        .bind(id)
        .execute(&app.db)
        .await?;
    app.audit
        .record(
            &user.actor(),
            Entry::new("user.password_reset").target("user", id),
        )
        .await?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Serialize, sqlx::FromRow)]
pub struct TokenRow {
    id: i64,
    user_id: i64,
    username: String,
    name: String,
    token_prefix: String,
    scopes: String,
    created_at: String,
    expires_at: Option<String>,
    last_used_at: Option<String>,
    last_used_ip: Option<String>,
    revoked_at: Option<String>,
}

pub async fn list_tokens(State(app): State<AppState>, user: CurrentUser) -> ApiResult<Json<Value>> {
    // Admins sehen alle Tokens, alle anderen nur die eigenen.
    let rows: Vec<TokenRow> = sqlx::query_as(
        "SELECT t.id, t.user_id, u.username, t.name, t.token_prefix, t.scopes, t.created_at, t.expires_at,
                t.last_used_at, t.last_used_ip, t.revoked_at
         FROM api_tokens t JOIN users u ON u.id = t.user_id
         WHERE ? OR t.user_id = ? ORDER BY t.created_at DESC",
    )
    .bind(user.role == Role::Admin)
    .bind(user.id)
    .fetch_all(&app.db)
    .await?;
    let out: Vec<Value> = rows
        .into_iter()
        .map(|r| {
            let scopes: Value = serde_json::from_str(&r.scopes).unwrap_or(json!([]));
            let mut v = serde_json::to_value(&r).unwrap_or(json!({}));
            v["scopes"] = scopes;
            v
        })
        .collect();
    Ok(Json(Value::Array(out)))
}

#[derive(Deserialize)]
pub struct CreateToken {
    name: String,
    /// Höchste Berechtigung des Tokens; begrenzt auf die eigene Rolle.
    role: Role,
    /// Gültigkeit in Tagen; `None` = unbegrenzt.
    expires_in_days: Option<i64>,
}

pub async fn create_token(
    State(app): State<AppState>,
    user: CurrentUser,
    ApiJson(req): ApiJson<CreateToken>,
) -> ApiResult<Json<Value>> {
    if !matches!(user.via, crate::auth::AuthVia::Session { .. }) {
        return Err(ApiError::Forbidden(
            "tokens can only be created in a browser session".into(),
        ));
    }
    let name = req.name.trim();
    if name.is_empty() || name.len() > 100 {
        return Err(ApiError::validation("Der Name braucht 1 bis 100 Zeichen."));
    }
    if req.role > user.role {
        return Err(ApiError::Forbidden(
            "a token cannot have more rights than its owner".into(),
        ));
    }
    let expires = match req.expires_in_days {
        Some(d) if !(1..=3650).contains(&d) => {
            return Err(ApiError::validation(
                "Die Gültigkeit liegt zwischen 1 und 3650 Tagen.",
            ));
        }
        Some(d) => Some(db::ts(chrono::Utc::now() + chrono::Duration::days(d))),
        None => None,
    };
    let secret = format!("{TOKEN_PREFIX}{}", random_token());
    let prefix: String = secret.chars().take(TOKEN_PREFIX.len() + 8).collect();
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO api_tokens (user_id, name, token_prefix, token_hash, scopes, expires_at)
         VALUES (?, ?, ?, ?, ?, ?) RETURNING id",
    )
    .bind(user.id)
    .bind(name)
    .bind(&prefix)
    .bind(sha256_hex(&secret))
    .bind(json!([req.role.scope()]).to_string())
    .bind(&expires)
    .fetch_one(&app.db)
    .await?;
    app.audit
        .record(
            &user.actor(),
            Entry::new("token.create")
                .target("api_token", id)
                .meta(json!({ "name": name, "scope": req.role.scope(), "expires_at": expires })),
        )
        .await?;
    // Das Token wird genau einmal im Klartext ausgeliefert.
    Ok(Json(
        json!({ "id": id, "token": secret, "token_prefix": prefix, "expires_at": expires }),
    ))
}

pub async fn revoke_token(
    State(app): State<AppState>,
    user: CurrentUser,
    ApiPath(id): ApiPath<i64>,
) -> ApiResult<Json<Value>> {
    let owner: Option<i64> = sqlx::query_scalar("SELECT user_id FROM api_tokens WHERE id = ?")
        .bind(id)
        .fetch_optional(&app.db)
        .await?;
    let owner = owner.ok_or(ApiError::NotFound)?;
    if owner != user.id {
        user.require(Role::Admin)?;
    }
    sqlx::query("UPDATE api_tokens SET revoked_at = COALESCE(revoked_at, ?) WHERE id = ?")
        .bind(db::now())
        .bind(id)
        .execute(&app.db)
        .await?;
    app.audit
        .record(
            &user.actor(),
            Entry::new("token.revoke").target("api_token", id),
        )
        .await?;
    Ok(Json(json!({ "ok": true })))
}
