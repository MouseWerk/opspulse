//! File-Drop: Upload mit Kurzlink, TTL, optionalem Passwort.

use std::time::Duration;

use axum::Json;
use axum::Router;
use axum::body::Body;
use axum::extract::{Multipart, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::get;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;

use crate::audit::Entry;
use crate::auth::{ClientIp, CurrentUser, Role};
use crate::crypto::{hash_password, random_base62, verify_password};
use crate::db;
use crate::error::{ApiError, ApiPath, ApiResult};
use crate::state::AppState;

use super::base_url;

const MIN_TTL: i64 = 300;
const MAX_TTL: i64 = 30 * 24 * 3600;

#[derive(Serialize, sqlx::FromRow)]
pub struct FileRow {
    id: i64,
    slug: String,
    original_name: String,
    content_type: String,
    size_bytes: i64,
    sha256: String,
    #[sqlx(default)]
    has_password: bool,
    uploaded_by_name: String,
    created_at: String,
    expires_at: String,
    max_downloads: Option<i64>,
    download_count: i64,
    last_downloaded_at: Option<String>,
    deleted_at: Option<String>,
    delete_reason: Option<String>,
}

const FILE_COLUMNS: &str = "id, slug, original_name, content_type, size_bytes, sha256,
    (password_hash IS NOT NULL) AS has_password, uploaded_by_name, created_at, expires_at, max_downloads,
    download_count, last_downloaded_at, deleted_at, delete_reason";

fn with_link(r: &FileRow, base: &str) -> Value {
    let mut v = serde_json::to_value(r).unwrap_or(json!({}));
    v["url"] = json!(format!("{base}/d/{}", r.slug));
    v
}

#[derive(Deserialize)]
pub struct ListQuery {
    #[serde(default)]
    include_deleted: bool,
}

pub async fn list(
    State(app): State<AppState>,
    _u: CurrentUser,
    headers: HeaderMap,
    crate::error::ApiQuery(q): crate::error::ApiQuery<ListQuery>,
) -> ApiResult<Json<Value>> {
    let rows: Vec<FileRow> = sqlx::query_as(&format!(
        "SELECT {FILE_COLUMNS} FROM file_drops WHERE (? OR deleted_at IS NULL) ORDER BY id DESC LIMIT 500"
    ))
    .bind(q.include_deleted)
    .fetch_all(&app.db)
    .await?;
    let base = base_url(&app, &headers);
    Ok(Json(Value::Array(
        rows.iter().map(|r| with_link(r, &base)).collect(),
    )))
}

fn sanitize_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let cleaned: String = base.chars().filter(|c| !c.is_control()).take(255).collect();
    let cleaned = cleaned.trim().trim_start_matches('.').to_string();
    if cleaned.is_empty() {
        "datei".into()
    } else {
        cleaned
    }
}

pub async fn upload(
    State(app): State<AppState>,
    user: CurrentUser,
    headers: HeaderMap,
    mut multipart: Multipart,
) -> ApiResult<Json<Value>> {
    user.require(Role::Operator)?;
    let max = app.cfg.max_upload_bytes();
    let tmp_dir = app.cfg.files_dir().join("tmp");
    tokio::fs::create_dir_all(&tmp_dir)
        .await
        .map_err(|e| ApiError::Internal(e.into()))?;
    let storage_key = uuid::Uuid::new_v4().to_string();
    let tmp_path = tmp_dir.join(&storage_key);

    let mut ttl: i64 = 24 * 3600;
    let mut password: Option<String> = None;
    let mut max_downloads: Option<i64> = None;
    let mut file_meta: Option<(String, String, i64, String)> = None;

    let cleanup = |p: std::path::PathBuf| async move {
        let _ = tokio::fs::remove_file(p).await;
    };

    while let Some(mut field) = multipart
        .next_field()
        .await
        .map_err(|e| ApiError::bad_request(e.to_string()))?
    {
        match field.name().unwrap_or("") {
            "file" => {
                if file_meta.is_some() {
                    cleanup(tmp_path.clone()).await;
                    return Err(ApiError::bad_request("only one file per upload"));
                }
                let name = sanitize_name(field.file_name().unwrap_or("datei"));
                let ctype = field
                    .content_type()
                    .map(str::to_string)
                    .filter(|c| c.len() < 200 && c.contains('/'))
                    .unwrap_or_else(|| "application/octet-stream".into());
                let mut out = tokio::fs::File::create(&tmp_path)
                    .await
                    .map_err(|e| ApiError::Internal(e.into()))?;
                let mut hasher = Sha256::new();
                let mut size: u64 = 0;
                loop {
                    let chunk = match field.chunk().await {
                        Ok(Some(c)) => c,
                        Ok(None) => break,
                        Err(e) => {
                            cleanup(tmp_path.clone()).await;
                            return Err(ApiError::bad_request(e.to_string()));
                        }
                    };
                    size += chunk.len() as u64;
                    if size > max {
                        drop(out);
                        cleanup(tmp_path.clone()).await;
                        return Err(ApiError::PayloadTooLarge);
                    }
                    hasher.update(&chunk);
                    if let Err(e) = out.write_all(&chunk).await {
                        cleanup(tmp_path.clone()).await;
                        return Err(ApiError::Internal(e.into()));
                    }
                }
                if let Err(e) = out.sync_all().await {
                    cleanup(tmp_path.clone()).await;
                    return Err(ApiError::Internal(e.into()));
                }
                file_meta = Some((name, ctype, size as i64, hex::encode(hasher.finalize())));
            }
            "ttl_seconds" => {
                let t = field.text().await.unwrap_or_default();
                ttl = t
                    .trim()
                    .parse()
                    .map_err(|_| ApiError::bad_request("ttl_seconds must be a number"))?;
            }
            "password" => {
                let p = field.text().await.unwrap_or_default();
                if !p.is_empty() {
                    password = Some(p);
                }
            }
            "max_downloads" => {
                let t = field.text().await.unwrap_or_default();
                if !t.trim().is_empty() {
                    max_downloads =
                        Some(t.trim().parse().map_err(|_| {
                            ApiError::bad_request("max_downloads must be a number")
                        })?);
                }
            }
            _ => {}
        }
    }

    let Some((name, ctype, size, sha)) = file_meta else {
        return Err(ApiError::bad_request("multipart field 'file' is missing"));
    };
    let fail = |e: ApiError| {
        let p = tmp_path.clone();
        async move {
            let _ = tokio::fs::remove_file(p).await;
            Err::<Json<Value>, _>(e)
        }
    };
    if !(MIN_TTL..=MAX_TTL).contains(&ttl) {
        return fail(ApiError::validation(
            "Die Lebensdauer liegt zwischen 5 Minuten und 30 Tagen.",
        ))
        .await;
    }
    if max_downloads.is_some_and(|m| !(1..=10_000).contains(&m)) {
        return fail(ApiError::validation("Höchstens 10 000 Downloads.")).await;
    }
    if password
        .as_ref()
        .is_some_and(|p| p.chars().count() < 6 || p.len() > 256)
    {
        return fail(ApiError::validation(
            "Das Passwort braucht 6 bis 256 Zeichen.",
        ))
        .await;
    }
    let password_hash = match password.as_deref().map(hash_password).transpose() {
        Ok(h) => h,
        Err(e) => return fail(ApiError::Internal(e)).await,
    };

    let final_path = app.cfg.files_dir().join(&storage_key);
    if let Err(e) = tokio::fs::rename(&tmp_path, &final_path).await {
        return fail(ApiError::Internal(e.into())).await;
    }
    let now = chrono::Utc::now();
    let expires = db::ts(now + chrono::Duration::seconds(ttl));
    let slug = random_base62(10);
    let id: i64 = match sqlx::query_scalar(
        "INSERT INTO file_drops (slug, storage_key, original_name, content_type, size_bytes, sha256, password_hash,
            uploaded_by_user_id, uploaded_by_name, created_at, expires_at, max_downloads)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?) RETURNING id",
    )
    .bind(&slug)
    .bind(&storage_key)
    .bind(&name)
    .bind(&ctype)
    .bind(size)
    .bind(&sha)
    .bind(&password_hash)
    .bind(user.id)
    .bind(&user.username)
    .bind(db::ts(now))
    .bind(&expires)
    .bind(max_downloads)
    .fetch_one(&app.db)
    .await
    {
        Ok(id) => id,
        Err(e) => {
            let _ = tokio::fs::remove_file(&final_path).await;
            return Err(e.into());
        }
    };
    app.audit
        .record(
            &user.actor(),
            Entry::new("file.upload")
                .target("file_drop", id)
                .meta(json!({
                    "name": name, "size": size, "sha256": sha, "expires_at": expires,
                    "password": password_hash.is_some(), "max_downloads": max_downloads
                })),
        )
        .await?;
    let row: FileRow = sqlx::query_as(&format!(
        "SELECT {FILE_COLUMNS} FROM file_drops WHERE id = ?"
    ))
    .bind(id)
    .fetch_one(&app.db)
    .await?;
    Ok(Json(with_link(&row, &base_url(&app, &headers))))
}

pub async fn remove(
    State(app): State<AppState>,
    user: CurrentUser,
    ApiPath(id): ApiPath<i64>,
) -> ApiResult<Json<Value>> {
    user.require(Role::Operator)?;
    let row: Option<(String, Option<i64>)> = sqlx::query_as(
        "SELECT storage_key, uploaded_by_user_id FROM file_drops WHERE id = ? AND deleted_at IS NULL",
    )
    .bind(id)
    .fetch_optional(&app.db)
    .await?;
    let (key, owner) = row.ok_or(ApiError::NotFound)?;
    if owner != Some(user.id) {
        user.require(Role::Admin)?;
    }
    delete_file(&app, id, &key, "manual").await?;
    app.audit
        .record(
            &user.actor(),
            Entry::new("file.delete").target("file_drop", id),
        )
        .await?;
    Ok(Json(json!({ "ok": true })))
}

/// Löscht die Datei auf der Platte und markiert den Datensatz.
pub async fn delete_file(
    app: &AppState,
    id: i64,
    storage_key: &str,
    reason: &str,
) -> Result<(), sqlx::Error> {
    let path = app.cfg.files_dir().join(storage_key);
    if let Err(e) = tokio::fs::remove_file(&path).await {
        if e.kind() != std::io::ErrorKind::NotFound {
            tracing::warn!(error = %e, path = %path.display(), "could not delete file");
        }
    }
    sqlx::query("UPDATE file_drops SET deleted_at = ?, delete_reason = ? WHERE id = ? AND deleted_at IS NULL")
        .bind(db::now())
        .bind(reason)
        .bind(id)
        .execute(&app.db)
        .await?;
    Ok(())
}

// --- Öffentlicher Download -------------------------------------------------------

pub fn public_download_routes() -> Router<AppState> {
    Router::new().route("/d/{slug}", get(download_get).post(download_post))
}

#[derive(sqlx::FromRow)]
struct DropRow {
    id: i64,
    storage_key: String,
    original_name: String,
    size_bytes: i64,
    password_hash: Option<String>,
}

async fn find_drop(app: &AppState, slug: &str) -> Result<Option<DropRow>, sqlx::Error> {
    if slug.len() > 32 || !slug.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Ok(None);
    }
    sqlx::query_as(
        "SELECT id, storage_key, original_name, size_bytes, password_hash FROM file_drops
         WHERE slug = ? AND deleted_at IS NULL AND expires_at > ?
           AND (max_downloads IS NULL OR download_count < max_downloads)",
    )
    .bind(slug)
    .bind(db::now())
    .fetch_optional(&app.db)
    .await
}

fn page(title: &str, body: &str, status: StatusCode) -> Response {
    let html = format!(
        r#"<!doctype html><html lang="de"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<meta name="robots" content="noindex"><title>{title}</title><style>
:root{{color-scheme:dark;--bg:#0e1013;--panel:#16191e;--line:#2a2f37;--text:#e6e8eb;--muted:#9aa3ad;--accent:#7cc4a4}}
body{{margin:0;min-height:100vh;display:grid;place-items:center;background:var(--bg);color:var(--text);font:15px/1.5 system-ui,sans-serif}}
main{{width:min(420px,calc(100% - 32px));background:var(--panel);border:1px solid var(--line);border-radius:8px;padding:24px}}
h1{{font-size:17px;margin:0 0 6px}}p{{color:var(--muted);margin:0 0 16px;word-break:break-word}}
label{{display:block;font-size:13px;color:var(--muted);margin-bottom:6px}}
input{{width:100%;box-sizing:border-box;padding:9px 10px;border-radius:6px;border:1px solid var(--line);background:var(--bg);color:var(--text);font:inherit}}
button{{margin-top:14px;width:100%;padding:9px;border:0;border-radius:6px;background:var(--accent);color:#0b1210;font:600 15px system-ui,sans-serif;cursor:pointer}}
.err{{color:#f0a0a0}}</style></head><body><main>{body}</main></body></html>"#
    );
    let mut r = (status, Html(html)).into_response();
    let h = r.headers_mut();
    h.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("default-src 'none'; style-src 'unsafe-inline'; form-action 'self'; frame-ancestors 'none'"),
    );
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    r
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn not_found() -> Response {
    page(
        "Nicht gefunden",
        "<h1>Datei nicht verfügbar</h1><p>Der Link ist abgelaufen, wurde gelöscht oder hat sein Download-Limit erreicht.</p>",
        StatusCode::NOT_FOUND,
    )
}

fn password_form(name: &str, error: bool) -> Response {
    let err = if error {
        r#"<p class="err" role="alert">Das Passwort stimmt nicht.</p>"#
    } else {
        ""
    };
    page(
        "Datei herunterladen",
        &format!(
            r#"<h1>{}</h1><p>Diese Datei ist mit einem Passwort geschützt.</p>{err}
<form method="post"><label for="pw">Passwort</label><input id="pw" name="password" type="password" autocomplete="off" autofocus required>
<button type="submit">Herunterladen</button></form>"#,
            esc(name)
        ),
        if error {
            StatusCode::UNAUTHORIZED
        } else {
            StatusCode::OK
        },
    )
}

async fn download_get(State(app): State<AppState>, ApiPath(slug): ApiPath<String>) -> Response {
    match find_drop(&app, &slug).await {
        Ok(Some(d)) if d.password_hash.is_some() => password_form(&d.original_name, false),
        Ok(Some(d)) => serve(&app, d).await,
        Ok(None) => not_found(),
        Err(e) => {
            tracing::error!(error = %e, "file lookup failed");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

#[derive(Deserialize)]
struct PasswordForm {
    password: String,
}

async fn download_post(
    State(app): State<AppState>,
    ClientIp(ip): ClientIp,
    ApiPath(slug): ApiPath<String>,
    axum::Form(form): axum::Form<PasswordForm>,
) -> Response {
    let key = format!("drop:{slug}:{}", ip.as_deref().unwrap_or("?"));
    if !app.limiter.check(&key, 10, Duration::from_secs(900)) {
        return page(
            "Zu viele Versuche",
            "<h1>Zu viele Versuche</h1><p>Bitte warte eine Viertelstunde und versuche es dann erneut.</p>",
            StatusCode::TOO_MANY_REQUESTS,
        );
    }
    match find_drop(&app, &slug).await {
        Ok(Some(d)) => match &d.password_hash {
            Some(h) if verify_password(&form.password, h) => serve(&app, d).await,
            Some(_) => password_form(&d.original_name, true),
            None => serve(&app, d).await,
        },
        Ok(None) => not_found(),
        Err(e) => {
            tracing::error!(error = %e, "file lookup failed");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

async fn serve(app: &AppState, d: DropRow) -> Response {
    // Zähler atomar erhöhen; schlägt das fehl, wurde das Limit gerade erreicht.
    let counted = sqlx::query(
        "UPDATE file_drops SET download_count = download_count + 1, last_downloaded_at = ?
         WHERE id = ? AND deleted_at IS NULL AND (max_downloads IS NULL OR download_count < max_downloads)",
    )
    .bind(db::now())
    .bind(d.id)
    .execute(&app.db)
    .await;
    match counted {
        Ok(r) if r.rows_affected() == 1 => {}
        Ok(_) => return not_found(),
        Err(e) => {
            tracing::error!(error = %e, "download count failed");
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
    }
    let path = app.cfg.files_dir().join(&d.storage_key);
    let file = match tokio::fs::File::open(&path).await {
        Ok(f) => f,
        Err(e) => {
            tracing::error!(error = %e, path = %path.display(), "file missing on disk");
            return not_found();
        }
    };
    let stream = tokio_util::io::ReaderStream::with_capacity(file, 64 * 1024);
    let ascii: String = d
        .original_name
        .chars()
        .map(|c| {
            if c.is_ascii_graphic() && c != '"' && c != '\\' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let disposition = format!(
        "attachment; filename=\"{ascii}\"; filename*=UTF-8''{}",
        urlencoding::encode(&d.original_name)
    );
    let mut r = Response::new(Body::from_stream(stream));
    let h = r.headers_mut();
    // Immer als Download ausliefern, nie im Kontext dieser Origin rendern.
    h.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/octet-stream"),
    );
    if let Ok(v) = HeaderValue::from_str(&disposition) {
        h.insert(header::CONTENT_DISPOSITION, v);
    }
    if let Ok(v) = HeaderValue::from_str(&d.size_bytes.to_string()) {
        h.insert(header::CONTENT_LENGTH, v);
    }
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    h.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("default-src 'none'; sandbox"),
    );
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_sanitized() {
        assert_eq!(sanitize_name("../../etc/passwd"), "passwd");
        assert_eq!(sanitize_name("C:\\Users\\x\\dump.sql"), "dump.sql");
        assert_eq!(sanitize_name(".bashrc"), "bashrc");
        assert_eq!(sanitize_name("a\u{0}b.txt"), "ab.txt");
        assert_eq!(sanitize_name(""), "datei");
    }
}
