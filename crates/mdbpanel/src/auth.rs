//! Panel authentication: Argon2id password hashes, opaque session tokens stored as
//! SHA-256 hashes, a CSRF guard and a simple per-IP login rate limiter.

use crate::error::ApiError;
use crate::state::AppState;
use crate::util::{now, random_token, sha256_hex};
use anyhow::{anyhow, Result};
use argon2::password_hash::{PasswordHasher, PasswordVerifier};
use argon2::{Argon2, PasswordHash};
use axum::extract::FromRequestParts;
use axum::http::request::Parts;
use axum_extra::extract::cookie::CookieJar;
use serde::Serialize;
use sqlx::SqlitePool;
use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub const SESSION_COOKIE: &str = "mdbp_session";
/// Mutating requests must carry this header. Browsers can't set custom headers
/// cross-origin without a CORS preflight (which we never allow), so this blocks CSRF.
pub const CSRF_HEADER: &str = "x-mdbp-csrf";

pub fn hash_password(password: &str) -> Result<String> {
    Argon2::default()
        .hash_password(password.as_bytes())
        .map(|h| h.to_string())
        .map_err(|e| anyhow!("hashing password: {e}"))
}

pub fn verify_password(password: &str, hash: &str) -> bool {
    match PasswordHash::new(hash) {
        Ok(parsed) => Argon2::default()
            .verify_password(password.as_bytes(), &parsed)
            .is_ok(),
        Err(_) => false,
    }
}

/// A plausible email address: `local@domain.tld`, no whitespace or separators that could break headers.
pub fn valid_email(e: &str) -> bool {
    let e = e.trim();
    e.len() <= 254
        && !e.contains(|c: char| c.is_whitespace() || c.is_control() || matches!(c, ',' | ';' | '<' | '>' | '"' | '(' | ')' | '\\'))
        && e.split_once('@').is_some_and(|(l, d)| !l.is_empty() && l.len() <= 64 && !d.contains('@') && d.contains('.') && !d.starts_with('.') && !d.ends_with('.') && !d.contains(".."))
}

/// Set the password of the account identified by `login` (email, or a legacy username), creating
/// it when it does not exist. Used by the installer and the recovery CLI. Re-enables the account.
pub async fn upsert_user(db: &SqlitePool, login: &str, password: &str) -> Result<()> {
    let hash = hash_password(password)?;
    let login = login.trim();
    let found: Option<i64> = sqlx::query_scalar("SELECT id FROM users WHERE lower(email) = lower(?1) OR lower(username) = lower(?1) LIMIT 1").bind(login).fetch_optional(db).await?;
    let id = match found {
        Some(id) => {
            sqlx::query("UPDATE users SET password_hash = ?, disabled = 0, must_change_password = 0 WHERE id = ?").bind(&hash).bind(id).execute(db).await?;
            id
        }
        None => {
            let email = if login.contains('@') { login.to_lowercase() } else { String::new() };
            sqlx::query("INSERT INTO users(username, password_hash, created_at, email) VALUES(?, ?, ?, ?)")
                .bind(login.to_lowercase())
                .bind(&hash)
                .bind(now())
                .bind(email)
                .execute(db)
                .await?
                .last_insert_rowid()
        }
    };
    // A new password ends every existing session of that user.
    sqlx::query("DELETE FROM sessions WHERE user_id = ?").bind(id).execute(db).await?;
    Ok(())
}

pub async fn user_count(db: &SqlitePool) -> Result<i64> {
    Ok(sqlx::query_scalar("SELECT COUNT(*) FROM users").fetch_one(db).await?)
}

/// Returns the raw session token (to be put in the cookie).
pub async fn create_session(
    db: &SqlitePool,
    user_id: i64,
    hours: i64,
    ip: Option<&str>,
    ua: Option<&str>,
) -> Result<String> {
    let token = random_token::<32>();
    let ts = now();
    sqlx::query("INSERT INTO sessions(token_hash, user_id, created_at, expires_at, ip, user_agent) VALUES(?,?,?,?,?,?)")
        .bind(sha256_hex(&token))
        .bind(user_id)
        .bind(ts)
        .bind(ts + hours * 3600)
        .bind(ip)
        .bind(ua.map(|s| s.chars().take(255).collect::<String>()))
        .execute(db)
        .await?;
    sqlx::query("DELETE FROM sessions WHERE expires_at < ?")
        .bind(ts)
        .execute(db)
        .await?;
    Ok(token)
}

pub async fn delete_session(db: &SqlitePool, token: &str) -> Result<()> {
    sqlx::query("DELETE FROM sessions WHERE token_hash = ?")
        .bind(sha256_hex(token))
        .execute(db)
        .await?;
    Ok(())
}

#[derive(Debug, Clone, Serialize)]
pub struct AuthUser {
    pub id: i64,
    pub username: String,
    pub full_name: String,
    pub job_title: String,
    pub phone: String,
    /// 0 = no photo; otherwise changes whenever the photo does (cache-busting).
    pub avatar_version: i64,
    pub email: String,
    pub role_id: i64,
    pub role: String,
    /// Permission ids granted by the role ("*" = everything).
    pub permissions: Vec<String>,
    /// An administrator set this password; it must be replaced before anything else works.
    pub must_change_password: bool,
    /// Older accounts signed in with a username; they must add an email address first.
    pub email_required: bool,
    /// The role demands two-factor authentication and it is not set up yet.
    pub two_factor_required: bool,
    pub totp_enabled: bool,
}

impl AuthUser {
    pub fn can(&self, perm: &str) -> bool {
        crate::perms::has(&self.permissions, perm)
    }

    /// True while the account must finish securing itself before using the panel.
    pub fn gated(&self) -> bool {
        self.must_change_password || self.two_factor_required || self.email_required
    }
}

/// Extractor: rejects with 401 unless a valid session cookie is present.
/// For non-GET/HEAD methods it also enforces the CSRF header. (The policy middleware has
/// normally resolved the user already; the extractor then reuses it.)
impl FromRequestParts<AppState> for AuthUser {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, Self::Rejection> {
        if !matches!(parts.method.as_str(), "GET" | "HEAD" | "OPTIONS") && parts.headers.get(CSRF_HEADER).is_none() {
            return Err(ApiError::forbidden("Missing CSRF header"));
        }
        if let Some(u) = parts.extensions.get::<AuthUser>() {
            return Ok(u.clone());
        }
        let jar = CookieJar::from_headers(&parts.headers);
        let token = jar.get(SESSION_COOKIE).map(|c| c.value().to_string()).ok_or_else(ApiError::unauthorized)?;
        lookup_session(&state.db, &token).await?.ok_or_else(ApiError::unauthorized)
    }
}

type SessionRow = (i64, String, String, String, i64, String, String, i64, i64, i64, String, String, i64);

pub async fn lookup_session(db: &SqlitePool, token: &str) -> Result<Option<AuthUser>> {
    let row: Option<SessionRow> = sqlx::query_as(
        "SELECT u.id, u.username, u.full_name, u.email, u.role_id, r.name, r.permissions, u.must_change_password, r.require_2fa, u.totp_enabled, u.job_title, u.phone, u.avatar_version
         FROM sessions s JOIN users u ON u.id = s.user_id JOIN roles r ON r.id = u.role_id
         WHERE s.token_hash = ? AND s.expires_at > ? AND u.disabled = 0",
    )
    .bind(sha256_hex(token))
    .bind(now())
    .fetch_optional(db)
    .await?;
    Ok(row.map(|(id, username, full_name, email, role_id, role, perms, must_change, require_2fa, totp, job_title, phone, avatar_version)| AuthUser {
        id,
        job_title,
        phone,
        avatar_version,
        email_required: email.is_empty(),
        email,
        username,
        full_name,
        role_id,
        role,
        permissions: serde_json::from_str(&perms).unwrap_or_default(),
        must_change_password: must_change != 0,
        two_factor_required: require_2fa != 0 && totp == 0,
        totp_enabled: totp != 0,
    }))
}

/// Session check without the CSRF requirement — for proxied apps (phpMyAdmin)
/// that post their own forms and carry their own CSRF tokens.
pub async fn session_from_headers(db: &SqlitePool, headers: &axum::http::HeaderMap) -> Option<AuthUser> {
    let jar = CookieJar::from_headers(headers);
    let token = jar.get(SESSION_COOKIE)?.value().to_string();
    lookup_session(db, &token).await.ok().flatten()
}

/// Replace a user's password and sign out their sessions, optionally keeping one (the caller's).
pub async fn set_password(db: &SqlitePool, user_id: i64, password: &str, must_change: bool, keep_token: Option<&str>) -> Result<()> {
    let hash = hash_password(password)?;
    sqlx::query("UPDATE users SET password_hash = ?, must_change_password = ? WHERE id = ?").bind(hash).bind(must_change as i64).bind(user_id).execute(db).await?;
    match keep_token {
        Some(t) => sqlx::query("DELETE FROM sessions WHERE user_id = ? AND token_hash != ?").bind(user_id).bind(sha256_hex(t)).execute(db).await?,
        None => sqlx::query("DELETE FROM sessions WHERE user_id = ?").bind(user_id).execute(db).await?,
    };
    Ok(())
}

/// Fixed-window login limiter: `max` failed attempts per `window` per IP.
pub struct LoginLimiter {
    inner: Mutex<HashMap<IpAddr, (u32, Instant)>>,
    max: u32,
    window: Duration,
}

impl LoginLimiter {
    pub fn new(max: u32, window: Duration) -> Self {
        Self { inner: Mutex::new(HashMap::new()), max, window }
    }

    /// Returns remaining lockout seconds if the IP is currently blocked.
    pub fn blocked(&self, ip: IpAddr) -> Option<u64> {
        let map = self.inner.lock().unwrap();
        map.get(&ip).and_then(|(count, start)| {
            let elapsed = start.elapsed();
            (*count >= self.max && elapsed < self.window)
                .then(|| (self.window - elapsed).as_secs().max(1))
        })
    }

    pub fn record_failure(&self, ip: IpAddr) {
        let mut map = self.inner.lock().unwrap();
        let entry = map.entry(ip).or_insert((0, Instant::now()));
        if entry.1.elapsed() >= self.window {
            *entry = (0, Instant::now());
        }
        entry.0 += 1;
        if map.len() > 10_000 {
            let window = self.window;
            map.retain(|_, (_, s)| s.elapsed() < window);
        }
    }

    pub fn reset(&self, ip: IpAddr) {
        self.inner.lock().unwrap().remove(&ip);
    }
}

/// Short-lived tickets handed out after a correct password when 2FA is required.
/// The ticket is the only thing the second step accepts; it dies after 5 wrong codes.
#[derive(Default)]
pub struct Tickets {
    inner: Mutex<HashMap<String, (i64, Instant, u32)>>,
}

const TICKET_TTL: Duration = Duration::from_secs(5 * 60);
const TICKET_MAX_TRIES: u32 = 5;

impl Tickets {
    pub fn create(&self, user_id: i64) -> String {
        let t = random_token::<24>();
        let mut m = self.inner.lock().unwrap();
        m.retain(|_, (_, at, _)| at.elapsed() < TICKET_TTL);
        m.insert(t.clone(), (user_id, Instant::now(), 0));
        t
    }

    pub fn peek(&self, ticket: &str) -> Option<i64> {
        let m = self.inner.lock().unwrap();
        m.get(ticket).filter(|(_, at, _)| at.elapsed() < TICKET_TTL).map(|(u, _, _)| *u)
    }

    /// Count a wrong code; burns the ticket after too many.
    pub fn fail(&self, ticket: &str) {
        let mut m = self.inner.lock().unwrap();
        if let Some(e) = m.get_mut(ticket) {
            e.2 += 1;
            if e.2 >= TICKET_MAX_TRIES {
                m.remove(ticket);
            }
        }
    }

    pub fn take(&self, ticket: &str) {
        self.inner.lock().unwrap().remove(ticket);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn password_roundtrip() {
        let h = hash_password("s3cret!").unwrap();
        assert!(verify_password("s3cret!", &h));
        assert!(!verify_password("wrong", &h));
        assert!(!verify_password("s3cret!", "garbage"));
    }

    #[test]
    fn ticket_burns_after_failures() {
        let t = Tickets::default();
        let id = t.create(7);
        assert_eq!(t.peek(&id), Some(7));
        for _ in 0..TICKET_MAX_TRIES {
            t.fail(&id);
        }
        assert_eq!(t.peek(&id), None);
        let id = t.create(7);
        t.take(&id);
        assert_eq!(t.peek(&id), None);
    }

    #[test]
    fn email_validation() {
        assert!(valid_email("alice@example.com"));
        assert!(valid_email(" Bob.Smith+tag@mail.example.co.uk "));
        for bad in ["", "alice", "alice@example", "@example.com", "a b@example.com", "a@@example.com", "a@example..com", "a@.example.com", "a@example.com\r\nBcc: x@y.z", "a,b@example.com", "<a@example.com>"] {
            assert!(!valid_email(bad), "{bad}");
        }
    }

    #[test]
    fn limiter_blocks_after_max() {
        let l = LoginLimiter::new(3, Duration::from_secs(60));
        let ip: IpAddr = "1.2.3.4".parse().unwrap();
        for _ in 0..2 {
            l.record_failure(ip);
        }
        assert!(l.blocked(ip).is_none());
        l.record_failure(ip);
        assert!(l.blocked(ip).is_some());
        l.reset(ip);
        assert!(l.blocked(ip).is_none());
    }
}
