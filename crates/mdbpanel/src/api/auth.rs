use super::ClientIp;
use crate::auth::{self, AuthUser, SESSION_COOKIE};
use crate::db::audit;
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use axum::extract::State;
use axum::http::{header, HeaderMap};
use axum::Json;
use axum_extra::extract::cookie::{Cookie, CookieJar, SameSite};
use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Deserialize)]
pub struct LoginReq {
    username: String,
    password: String,
}

// A real hash verified when the username doesn't exist, so response timing
// doesn't reveal which usernames are valid.
fn dummy_hash() -> &'static str {
    static H: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    H.get_or_init(|| auth::hash_password(&crate::util::random_token::<16>()).unwrap_or_default())
}

pub async fn login(
    State(st): State<AppState>,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    jar: CookieJar,
    Json(req): Json<LoginReq>,
) -> ApiResult<(CookieJar, Json<Value>)> {
    if let Some(secs) = st.limiter.blocked(ip) {
        return Err(ApiError::too_many(format!("Too many failed attempts. Try again in {secs} seconds.")));
    }
    let row: Option<(i64, String)> = sqlx::query_as("SELECT id, password_hash FROM users WHERE username = ?")
        .bind(req.username.trim())
        .fetch_optional(&st.db)
        .await?;
    let ok = match &row {
        Some((_, hash)) => auth::verify_password(&req.password, hash),
        None => {
            auth::verify_password(&req.password, dummy_hash());
            false
        }
    };
    let ip_s = ip.to_string();
    if !ok {
        st.limiter.record_failure(ip);
        audit(&st.db, None, Some(&ip_s), "auth.login_failed", Some(req.username.trim())).await;
        return Err(ApiError::new(axum::http::StatusCode::UNAUTHORIZED, "Invalid username or password"));
    }
    st.limiter.reset(ip);
    let (user_id, _) = row.unwrap();
    let ua = headers.get(header::USER_AGENT).and_then(|v| v.to_str().ok());
    let token = auth::create_session(&st.db, user_id, st.cfg.session_hours, Some(&ip_s), ua).await?;
    sqlx::query("UPDATE users SET last_login_at = ? WHERE id = ?")
        .bind(crate::util::now())
        .bind(user_id)
        .execute(&st.db)
        .await?;
    audit(&st.db, Some(user_id), Some(&ip_s), "auth.login", None).await;

    let cookie = Cookie::build((SESSION_COOKIE, token))
        .http_only(true)
        .secure(st.cfg.tls)
        .same_site(SameSite::Strict)
        .path("/")
        .max_age(time_dur(st.cfg.session_hours * 3600))
        .build();
    Ok((jar.add(cookie), Json(json!({ "ok": true, "username": req.username.trim() }))))
}

fn time_dur(secs: i64) -> cookie::time::Duration {
    cookie::time::Duration::seconds(secs)
}

pub async fn logout(State(st): State<AppState>, _u: AuthUser, jar: CookieJar) -> ApiResult<(CookieJar, Json<Value>)> {
    if let Some(c) = jar.get(SESSION_COOKIE) {
        auth::delete_session(&st.db, c.value()).await?;
    }
    let jar = jar.remove(Cookie::build(SESSION_COOKIE).path("/"));
    Ok((jar, Json(json!({ "ok": true }))))
}

pub async fn me(u: AuthUser) -> Json<AuthUser> {
    Json(u)
}

#[derive(Deserialize)]
pub struct ChangePasswordReq {
    current: String,
    new: String,
}

pub async fn change_password(
    State(st): State<AppState>,
    ClientIp(ip): ClientIp,
    u: AuthUser,
    Json(req): Json<ChangePasswordReq>,
) -> ApiResult<Json<Value>> {
    if req.new.len() < 10 {
        return Err(ApiError::bad_request("New password must be at least 10 characters"));
    }
    let hash: String = sqlx::query_scalar("SELECT password_hash FROM users WHERE id = ?")
        .bind(u.id)
        .fetch_one(&st.db)
        .await?;
    if !auth::verify_password(&req.current, &hash) {
        return Err(ApiError::bad_request("Current password is incorrect"));
    }
    auth::upsert_user(&st.db, &u.username, &req.new).await?;
    audit(&st.db, Some(u.id), Some(&ip.to_string()), "auth.password_changed", None).await;
    Ok(Json(json!({ "ok": true })))
}
