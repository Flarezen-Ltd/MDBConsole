//! Reverse proxy `/pma/*` → nginx on loopback, gated by the panel session.

use super::templates::SIGNON_SCRIPT;
use crate::auth::{session_from_headers, SESSION_COOKIE};
use crate::state::AppState;
use axum::body::Body;
use axum::extract::{ConnectInfo, Request, State};
use axum::http::{header, HeaderMap, HeaderName, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Redirect, Response};
use futures::TryStreamExt;
use std::net::SocketAddr;
use std::sync::OnceLock;
use std::time::Duration;

const HOP_BY_HOP: &[&str] = &[
    "connection", "keep-alive", "proxy-authenticate", "proxy-authorization", "te", "trailer", "transfer-encoding", "upgrade",
];

fn client() -> &'static reqwest::Client {
    static C: OnceLock<reqwest::Client> = OnceLock::new();
    C.get_or_init(|| {
        reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(900))
            .pool_idle_timeout(Duration::from_secs(60))
            .build()
            .expect("proxy client")
    })
}

/// Remove the panel session cookie so it never reaches PHP.
fn strip_panel_cookie(v: &str) -> Option<String> {
    let kept: Vec<&str> = v
        .split(';')
        .map(str::trim)
        .filter(|c| !c.is_empty() && !c.starts_with(&format!("{SESSION_COOKIE}=")))
        .collect();
    (!kept.is_empty()).then(|| kept.join("; "))
}

/// `host` is the browser-facing host (Host header on HTTP/1, :authority on HTTP/2).
fn forward_headers(src: &HeaderMap, host: Option<HeaderValue>, client_ip: Option<String>, https: bool) -> HeaderMap {
    let mut out = HeaderMap::new();
    for (k, v) in src {
        let name = k.as_str();
        if HOP_BY_HOP.contains(&name) || name.starts_with("x-mdbpanel-") || name.starts_with("x-forwarded-") || name == "content-length" {
            continue;
        }
        if k == header::COOKIE {
            if let Some(c) = v.to_str().ok().and_then(strip_panel_cookie) {
                if let Ok(hv) = HeaderValue::from_str(&c) {
                    out.append(header::COOKIE, hv);
                }
            }
            continue;
        }
        out.append(k.clone(), v.clone());
    }
    out.insert(HeaderName::from_static("x-forwarded-proto"), HeaderValue::from_static(if https { "https" } else { "http" }));
    if let Some(host) = host.or_else(|| src.get(header::HOST).cloned()) {
        out.insert(HeaderName::from_static("x-forwarded-host"), host);
    }
    if let Some(ip) = client_ip.and_then(|i| HeaderValue::from_str(&i).ok()) {
        out.insert(HeaderName::from_static("x-forwarded-for"), ip);
    }
    out
}

fn query_param<'a>(q: Option<&'a str>, key: &str) -> Option<&'a str> {
    q?.split('&').find_map(|kv| kv.split_once('=').filter(|(k, _)| *k == key).map(|(_, v)| v))
}

pub async fn handler(State(st): State<AppState>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let is_get = parts.method == axum::http::Method::GET;

    match session_from_headers(&st.db, &parts.headers).await {
        None => return if is_get { Redirect::to("/login").into_response() } else { StatusCode::UNAUTHORIZED.into_response() },
        // phpMyAdmin runs with full administrator rights on the database, so it needs its own permission.
        Some(u) if u.gated() || !u.can("phpmyadmin.use") => return (StatusCode::FORBIDDEN, "Your role is not allowed to use phpMyAdmin.").into_response(),
        Some(_) => {}
    }
    let Some(target) = st.pma.target().await else {
        return if is_get { Redirect::to("/phpmyadmin").into_response() } else { StatusCode::NOT_FOUND.into_response() };
    };

    let path = parts.uri.path();
    let path = if path == "/pma" { "/pma/" } else { path };
    let query = parts.uri.query();
    let url = match query {
        Some(q) => format!("http://127.0.0.1:{}{path}?{q}", target.port),
        None => format!("http://127.0.0.1:{}{path}", target.port),
    };

    let client_ip = parts.extensions.get::<ConnectInfo<SocketAddr>>().map(|c| c.0.ip().to_string());
    let host = parts.uri.authority().and_then(|a| HeaderValue::from_str(a.as_str()).ok());
    let mut headers = forward_headers(&parts.headers, host, client_ip, st.cfg.tls);

    // One-click sign-on: inject credentials only for a valid one-time token.
    if path == format!("/pma/{SIGNON_SCRIPT}") {
        if let Some((user, pass)) = match query_param(query, "token") {
            Some(t) => st.pma.take_token(t).await,
            None => None,
        } {
            for (k, v) in [("x-mdbpanel-secret", target.secret.as_str()), ("x-mdbpanel-user", &user), ("x-mdbpanel-pass", &pass)] {
                if let Ok(hv) = HeaderValue::from_str(v) {
                    headers.insert(HeaderName::from_static(k), hv);
                }
            }
        }
    }

    let upstream = client()
        .request(parts.method.clone(), &url)
        .headers(headers)
        .body(reqwest::Body::wrap_stream(body.into_data_stream()))
        .send()
        .await;
    let upstream = match upstream {
        Ok(r) => r,
        Err(e) => {
            tracing::warn!("phpMyAdmin proxy error: {e}");
            return (StatusCode::BAD_GATEWAY, "phpMyAdmin is not responding. Check nginx and php-fpm on the phpMyAdmin page.").into_response();
        }
    };

    let mut resp = Response::builder().status(upstream.status());
    let origin = format!("http://127.0.0.1:{}", target.port);
    for (k, v) in upstream.headers() {
        if HOP_BY_HOP.contains(&k.as_str()) {
            continue;
        }
        if k == header::LOCATION {
            // Keep redirects on the panel's origin.
            if let Ok(loc) = v.to_str() {
                let fixed = loc.strip_prefix(&origin).unwrap_or(loc);
                if let Ok(hv) = HeaderValue::from_str(if fixed.is_empty() { "/" } else { fixed }) {
                    resp = resp.header(k, hv);
                    continue;
                }
            }
        }
        resp = resp.header(k, v);
    }
    let stream = upstream.bytes_stream().map_err(std::io::Error::other);
    resp.body(Body::from_stream(stream)).unwrap_or_else(|_| StatusCode::BAD_GATEWAY.into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_only_panel_cookie() {
        assert_eq!(strip_panel_cookie("mdbp_session=abc; pma_lang=en; phpMyAdmin=x").as_deref(), Some("pma_lang=en; phpMyAdmin=x"));
        assert_eq!(strip_panel_cookie("mdbp_session=abc"), None);
    }

    #[test]
    fn drops_spoofed_headers() {
        let mut h = HeaderMap::new();
        h.insert("x-mdbpanel-user", HeaderValue::from_static("root"));
        h.insert("x-forwarded-for", HeaderValue::from_static("1.2.3.4"));
        h.insert("accept", HeaderValue::from_static("text/html"));
        let out = forward_headers(&h, None, Some("9.9.9.9".into()), true);
        assert!(out.get("x-mdbpanel-user").is_none());
        assert_eq!(out.get("x-forwarded-for").unwrap(), "9.9.9.9");
        assert_eq!(out.get("x-forwarded-proto").unwrap(), "https");
        assert_eq!(out.get("accept").unwrap(), "text/html");
        assert!(out.get("x-forwarded-host").is_none());
        let mut h2 = HeaderMap::new();
        h2.insert(header::HOST, HeaderValue::from_static("panel.example:37674"));
        h2.insert("x-forwarded-host", HeaderValue::from_static("evil"));
        assert_eq!(forward_headers(&h2, None, None, true).get("x-forwarded-host").unwrap(), "panel.example:37674");
        // HTTP/2: no Host header, authority comes from the URI.
        let h2only = HeaderMap::new();
        let auth = Some(HeaderValue::from_static("203.0.113.5:37674"));
        assert_eq!(forward_headers(&h2only, auth, None, true).get("x-forwarded-host").unwrap(), "203.0.113.5:37674");
    }

    #[test]
    fn query_parsing() {
        assert_eq!(query_param(Some("a=1&token=xyz"), "token"), Some("xyz"));
        assert_eq!(query_param(None, "token"), None);
    }
}
