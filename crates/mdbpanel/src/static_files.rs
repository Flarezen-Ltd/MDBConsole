//! Serves the statically exported Next.js app embedded into the binary.

use axum::http::{header, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use rust_embed::Embed;

#[derive(Embed)]
#[folder = "../../web/out"]
struct Assets;

pub async fn handler(uri: Uri) -> Response {
    let path = uri.path().trim_start_matches('/');
    if path.starts_with("api/") {
        return (StatusCode::NOT_FOUND, "Not found").into_response();
    }
    let candidates = if path.is_empty() {
        vec!["index.html".to_string()]
    } else {
        let p = path.trim_end_matches('/');
        vec![p.to_string(), format!("{p}.html"), format!("{p}/index.html")]
    };
    for c in &candidates {
        if let Some(file) = Assets::get(c) {
            return serve(c, file.data.into_owned());
        }
    }
    // SPA fallback
    match Assets::get("index.html") {
        Some(f) => serve("index.html", f.data.into_owned()),
        None => (StatusCode::NOT_FOUND, "Not found").into_response(),
    }
}

fn serve(path: &str, body: Vec<u8>) -> Response {
    let mime = mime_guess::from_path(path).first_or_octet_stream();
    let cache = if path.starts_with("_next/static/") {
        "public, max-age=31536000, immutable"
    } else {
        "no-cache"
    };
    (
        [(header::CONTENT_TYPE, mime.as_ref().to_string()), (header::CACHE_CONTROL, cache.to_string())],
        body,
    )
        .into_response()
}
