use super::ClientIp;
use crate::auth::{self, AuthUser, SESSION_COOKIE};
use crate::db::audit;
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{header, HeaderMap};
use axum::Json;
use axum_extra::extract::cookie::{Cookie, CookieJar, SameSite};
use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Deserialize)]
pub struct LoginReq {
    /// The account's email address. (Older accounts without an email still use their username.)
    #[serde(alias = "username")]
    email: String,
    password: String,
}

// A real hash verified when the account doesn't exist, so response timing
// doesn't reveal which emails are registered.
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
    let row: Option<(i64, String)> = sqlx::query_as("SELECT id, password_hash FROM users WHERE disabled = 0 AND (lower(email) = lower(?1) OR (email = '' AND lower(username) = lower(?1)))")
        .bind(req.email.trim())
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
        audit(&st.db, None, Some(&ip_s), "auth.login_failed", Some(req.email.trim())).await;
        return Err(ApiError::new(axum::http::StatusCode::UNAUTHORIZED, "Invalid email or password"));
    }
    let (user_id, _) = row.unwrap();
    let needs_2fa: i64 = sqlx::query_scalar("SELECT totp_enabled FROM users WHERE id = ?").bind(user_id).fetch_one(&st.db).await?;
    if needs_2fa != 0 {
        // Password is right; the limiter is only cleared once the second factor passes.
        let ticket = st.tickets.create(user_id);
        return Ok((jar, Json(json!({ "needs_2fa": true, "ticket": ticket }))));
    }
    st.limiter.reset(ip);
    finish_login(&st, jar, user_id, req.email.trim(), &ip_s, &headers).await
}

async fn finish_login(
    st: &AppState,
    jar: CookieJar,
    user_id: i64,
    username: &str,
    ip_s: &str,
    headers: &HeaderMap,
) -> ApiResult<(CookieJar, Json<Value>)> {
    let ua = headers.get(header::USER_AGENT).and_then(|v| v.to_str().ok());
    let token = auth::create_session(&st.db, user_id, st.cfg.session_hours, Some(ip_s), ua).await?;
    sqlx::query("UPDATE users SET last_login_at = ? WHERE id = ?")
        .bind(crate::util::now())
        .bind(user_id)
        .execute(&st.db)
        .await?;
    audit(&st.db, Some(user_id), Some(ip_s), "auth.login", None).await;

    let cookie = Cookie::build((SESSION_COOKIE, token))
        .http_only(true)
        .secure(st.cfg.tls)
        .same_site(SameSite::Strict)
        .path("/")
        .max_age(time_dur(st.cfg.session_hours * 3600))
        .build();
    Ok((jar.add(cookie), Json(json!({ "ok": true, "username": username }))))
}

#[derive(Deserialize)]
pub struct Login2faReq {
    ticket: String,
    code: String,
}

/// Second login step: a 6-digit authenticator code or a one-time recovery code.
pub async fn login_2fa(
    State(st): State<AppState>,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    jar: CookieJar,
    Json(req): Json<Login2faReq>,
) -> ApiResult<(CookieJar, Json<Value>)> {
    if let Some(secs) = st.limiter.blocked(ip) {
        return Err(ApiError::too_many(format!("Too many failed attempts. Try again in {secs} seconds.")));
    }
    let user_id = st
        .tickets
        .peek(&req.ticket)
        .ok_or_else(|| ApiError::new(axum::http::StatusCode::UNAUTHORIZED, "Sign-in expired. Enter your password again."))?;
    let ip_s = ip.to_string();
    if !super::security::check_second_factor(&st, user_id, &req.code).await? {
        st.tickets.fail(&req.ticket);
        st.limiter.record_failure(ip);
        audit(&st.db, Some(user_id), Some(&ip_s), "auth.2fa_failed", None).await;
        return Err(ApiError::new(axum::http::StatusCode::UNAUTHORIZED, "Invalid authentication code"));
    }
    st.tickets.take(&req.ticket);
    st.limiter.reset(ip);
    let username: String = sqlx::query_scalar("SELECT username FROM users WHERE id = ?").bind(user_id).fetch_one(&st.db).await?;
    finish_login(&st, jar, user_id, &username, &ip_s, &headers).await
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
    jar: CookieJar,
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
    if auth::verify_password(&req.new, &hash) {
        return Err(ApiError::bad_request("Choose a password different from the current one"));
    }
    // Keep this session; every other session of the account is signed out.
    let token = jar.get(SESSION_COOKIE).map(|c| c.value().to_string());
    auth::set_password(&st.db, u.id, &req.new, false, token.as_deref()).await?;
    audit(&st.db, Some(u.id), Some(&ip.to_string()), "auth.password_changed", None).await;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
pub struct SetEmailReq {
    email: String,
    /// Re-entered so a borrowed, unlocked session can't redirect the account.
    password: String,
}

/// Set or change the sign-in email of the signed-in account.
pub async fn set_email(State(st): State<AppState>, ClientIp(ip): ClientIp, u: AuthUser, Json(req): Json<SetEmailReq>) -> ApiResult<Json<Value>> {
    let email = req.email.trim().to_lowercase();
    if !auth::valid_email(&email) {
        return Err(ApiError::bad_request("Enter a valid email address"));
    }
    let hash: String = sqlx::query_scalar("SELECT password_hash FROM users WHERE id = ?").bind(u.id).fetch_one(&st.db).await?;
    if !auth::verify_password(&req.password, &hash) {
        return Err(ApiError::bad_request("Password is incorrect"));
    }
    let taken: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users WHERE lower(email) = ? AND id != ?").bind(&email).bind(u.id).fetch_one(&st.db).await?;
    if taken > 0 {
        return Err(ApiError::conflict("Another account already uses that email address"));
    }
    sqlx::query("UPDATE users SET email = ? WHERE id = ?").bind(&email).bind(u.id).execute(&st.db).await?;
    audit(&st.db, Some(u.id), Some(&ip.to_string()), "auth.email_changed", Some(&email)).await;
    Ok(Json(json!({ "ok": true, "email": email })))
}

// ------------------------------------------------------------ profile

#[derive(Deserialize)]
pub struct ProfileReq {
    full_name: String,
    #[serde(default)]
    job_title: String,
    #[serde(default)]
    phone: String,
}

fn clean(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).collect::<String>().trim().to_string()
}

/// Update the signed-in person's own name, job title and phone.
pub async fn update_profile(State(st): State<AppState>, ClientIp(ip): ClientIp, u: AuthUser, Json(req): Json<ProfileReq>) -> ApiResult<Json<Value>> {
    let (name, title, phone) = (clean(&req.full_name), clean(&req.job_title), clean(&req.phone));
    if name.chars().count() > 80 || title.chars().count() > 80 {
        return Err(ApiError::bad_request("Name and job title can be up to 80 characters"));
    }
    if phone.chars().count() > 30 || !phone.chars().all(|c| c.is_ascii_digit() || matches!(c, '+' | '-' | '(' | ')' | ' ' | '.')) {
        return Err(ApiError::bad_request("Enter a phone number using digits, spaces and + - ( ) only"));
    }
    sqlx::query("UPDATE users SET full_name = ?, job_title = ?, phone = ? WHERE id = ?").bind(&name).bind(&title).bind(&phone).bind(u.id).execute(&st.db).await?;
    audit(&st.db, Some(u.id), Some(&ip.to_string()), "auth.profile_updated", None).await;
    Ok(Json(json!({ "ok": true })))
}

const MAX_AVATAR: usize = 300 * 1024;

/// PNG, JPEG or WebP by content (never by what the client claims); SVG and anything else is refused.
fn sniff_image(b: &[u8]) -> Option<&'static str> {
    if b.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        Some("image/png")
    } else if b.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if b.len() > 12 && &b[..4] == b"RIFF" && &b[8..12] == b"WEBP" {
        Some("image/webp")
    } else {
        None
    }
}

/// Upload the signed-in person's photo (raw image bytes; the browser resizes it first).
pub async fn upload_avatar(State(st): State<AppState>, ClientIp(ip): ClientIp, u: AuthUser, body: Bytes) -> ApiResult<Json<Value>> {
    if body.is_empty() || body.len() > MAX_AVATAR {
        return Err(ApiError::bad_request("The photo must be an image up to 300 KB (it is resized in your browser before upload)"));
    }
    let mime = sniff_image(&body).ok_or_else(|| ApiError::bad_request("Use a PNG, JPEG or WebP image"))?;
    let version = crate::util::now();
    sqlx::query("UPDATE users SET avatar = ?, avatar_mime = ?, avatar_version = ? WHERE id = ?").bind(body.to_vec()).bind(mime).bind(version).bind(u.id).execute(&st.db).await?;
    audit(&st.db, Some(u.id), Some(&ip.to_string()), "auth.avatar_changed", None).await;
    Ok(Json(json!({ "ok": true, "avatar_version": version })))
}

pub async fn delete_avatar(State(st): State<AppState>, ClientIp(ip): ClientIp, u: AuthUser) -> ApiResult<Json<Value>> {
    sqlx::query("UPDATE users SET avatar = NULL, avatar_mime = NULL, avatar_version = 0 WHERE id = ?").bind(u.id).execute(&st.db).await?;
    audit(&st.db, Some(u.id), Some(&ip.to_string()), "auth.avatar_removed", None).await;
    Ok(Json(json!({ "ok": true })))
}

/// Anyone signed in may see other people's photos (team list, audit views).
pub async fn get_avatar(State(st): State<AppState>, _u: AuthUser, Path(id): Path<i64>) -> Result<axum::response::Response, ApiError> {
    use axum::response::IntoResponse;
    let row: Option<(Option<Vec<u8>>, Option<String>)> = sqlx::query_as("SELECT avatar, avatar_mime FROM users WHERE id = ? AND disabled = 0").bind(id).fetch_optional(&st.db).await?;
    match row {
        Some((Some(bytes), Some(mime))) => Ok(([(header::CONTENT_TYPE, mime), (header::CACHE_CONTROL, "private, max-age=86400".to_string())], bytes).into_response()),
        _ => Err(ApiError::not_found("No photo")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_real_raster_images_pass() {
        assert_eq!(sniff_image(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0]), Some("image/png"));
        assert_eq!(sniff_image(&[0xFF, 0xD8, 0xFF, 0xE0, 0]), Some("image/jpeg"));
        assert_eq!(sniff_image(b"RIFF\x00\x00\x00\x00WEBPVP8 "), Some("image/webp"));
        assert_eq!(sniff_image(b"<svg xmlns='http://www.w3.org/2000/svg'><script>alert(1)</script></svg>"), None);
        assert_eq!(sniff_image(b"GIF89a"), None);
        assert_eq!(sniff_image(b""), None);
    }

    #[test]
    fn control_characters_are_stripped() {
        assert_eq!(clean("  Alice\r\n\t Rahman \u{7} "), "Alice Rahman");
    }
}
