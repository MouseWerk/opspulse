//! Eingebettetes Frontend und Sicherheits-Header.

use axum::body::Body;
use axum::http::{HeaderValue, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use rust_embed::RustEmbed;

#[derive(RustEmbed)]
// Relativ zum Crate-Verzeichnis. `$CARGO_MANIFEST_DIR` würde rust-embed nur mit dem
// Feature `interpolate-folder-path` auflösen; ohne es bliebe der Ordner stillschweigend leer.
#[folder = "../../frontend/dist"]
#[allow_missing = true]
struct Assets;

/// Liefert Dateien aus `frontend/dist`. Unbekannte Pfade ohne Dateiendung
/// bekommen `index.html` (Client-Routing der Single-Page-App).
pub async fn serve(uri: Uri) -> Response {
    let path = uri.path().trim_start_matches('/');
    if path.starts_with("api/") {
        return (StatusCode::NOT_FOUND, "not found").into_response();
    }
    if let Some(file) = Assets::get(path).filter(|_| !path.is_empty()) {
        return asset(path, file);
    }
    if looks_like_static_file(path) {
        return (StatusCode::NOT_FOUND, "not found").into_response();
    }
    match Assets::get("index.html") {
        Some(f) => asset("index.html", f),
        None => (
            StatusCode::SERVICE_UNAVAILABLE,
            [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
            "OpsPulse: Das Frontend ist in diesem Build nicht enthalten (frontend/dist fehlte beim Kompilieren). Die API läuft unter /api/v1.\n",
        )
            .into_response(),
    }
}

/// Fehlende statische Dateien bekommen 404 statt `index.html`. Ein Punkt im
/// letzten Pfadteil reicht dafür nicht als Merkmal: Seiten der App tragen
/// Namen wie `/units/ssh.service` oder `/quadlets/web.container` in der URL.
fn looks_like_static_file(path: &str) -> bool {
    const STATIC_EXT: [&str; 17] = [
        "js",
        "mjs",
        "css",
        "map",
        "json",
        "txt",
        "html",
        "ico",
        "png",
        "svg",
        "jpg",
        "jpeg",
        "webp",
        "woff",
        "woff2",
        "ttf",
        "webmanifest",
    ];
    if path.starts_with("assets/") {
        return true;
    }
    path.rsplit('/')
        .next()
        .and_then(|last| last.rsplit_once('.'))
        .is_some_and(|(_, ext)| STATIC_EXT.contains(&ext.to_ascii_lowercase().as_str()))
}

fn asset(path: &str, file: rust_embed::EmbeddedFile) -> Response {
    let mime = mime_guess::from_path(path).first_or_octet_stream();
    let mut r = Response::new(Body::from(file.data.into_owned()));
    let h = r.headers_mut();
    if let Ok(v) = HeaderValue::from_str(mime.as_ref()) {
        h.insert(header::CONTENT_TYPE, v);
    }
    // Vite-Assets tragen einen Hash im Namen und dürfen lange gecacht werden.
    let cache = if path.starts_with("assets/") {
        "public, max-age=31536000, immutable"
    } else {
        "no-cache"
    };
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static(cache));
    if let Ok(v) =
        HeaderValue::from_str(&format!("\"{}\"", hex::encode(file.metadata.sha256_hash())))
    {
        h.insert(header::ETAG, v);
    }
    r
}

/// Content-Security-Policy der Oberfläche. Monaco braucht Inline-Styles und
/// Web-Worker aus Blob-URLs; Skripte kommen nur von der eigenen Origin.
pub const CSP: &str = "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; \
    img-src 'self' data:; font-src 'self' data:; connect-src 'self'; worker-src 'self' blob:; \
    object-src 'none'; base-uri 'none'; frame-ancestors 'none'; form-action 'self'";

#[cfg(test)]
mod tests {
    use super::looks_like_static_file;

    #[test]
    fn spa_routes_with_dots_are_not_files() {
        assert!(!looks_like_static_file("units/ssh.service"));
        assert!(!looks_like_static_file("quadlets/web.container"));
        assert!(!looks_like_static_file("containers/app.example-1"));
        assert!(!looks_like_static_file("heartbeats/3"));
        assert!(looks_like_static_file("favicon.svg"));
        assert!(looks_like_static_file("assets/index-abc.js"));
        assert!(looks_like_static_file("assets/missing"));
        assert!(looks_like_static_file("theme-init.js"));
    }
}
