//! Two-factor authentication (TOTP + recovery codes) and the audit log.

use super::ClientIp;
use crate::auth::{self, AuthUser};
use crate::db::audit;
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use crate::totp;
use crate::util::{now, sha256_hex};
use axum::extract::{Query, State};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};

const ISSUER: &str = "MDBConsole";
const RECOVERY_COUNT: usize = 8;

/// Checks a TOTP code (single use per 30 s step) or a recovery code (single use).
pub async fn check_second_factor(st: &AppState, user_id: i64, input: &str) -> anyhow::Result<bool> {
    let input = input.trim();
    let row: (Option<String>, i64) = sqlx::query_as("SELECT totp_secret, totp_last_step FROM users WHERE id = ? AND totp_enabled = 1")
        .bind(user_id)
        .fetch_one(&st.db)
        .await?;
    let (Some(enc), last_step) = row else { return Ok(false) };
    let digits: String = input.chars().filter(|c| !c.is_whitespace()).collect();
    if digits.len() == 6 && digits.bytes().all(|b| b.is_ascii_digit()) {
        let secret = st.secrets.decrypt(&enc)?;
        let Some(step) = totp::verify(&secret, &digits, now(), last_step) else { return Ok(false) };
        // Conditional update makes "use each code once" atomic even with parallel requests.
        let done = sqlx::query("UPDATE users SET totp_last_step = ? WHERE id = ? AND totp_last_step < ?")
            .bind(step)
            .bind(user_id)
            .bind(step)
            .execute(&st.db)
            .await?;
        return Ok(done.rows_affected() == 1);
    }
    let hash = sha256_hex(&input.to_lowercase());
    let done = sqlx::query("UPDATE recovery_codes SET used_at = ? WHERE user_id = ? AND code_hash = ? AND used_at IS NULL")
        .bind(now())
        .bind(user_id)
        .bind(hash)
        .execute(&st.db)
        .await?;
    Ok(done.rows_affected() == 1)
}

async fn require_password(st: &AppState, user_id: i64, password: &str) -> ApiResult<()> {
    let hash: String = sqlx::query_scalar("SELECT password_hash FROM users WHERE id = ?").bind(user_id).fetch_one(&st.db).await?;
    if auth::verify_password(password, &hash) {
        Ok(())
    } else {
        Err(ApiError::bad_request("Password is incorrect"))
    }
}

pub async fn twofa_status(State(st): State<AppState>, u: AuthUser) -> ApiResult<Json<Value>> {
    let enabled: i64 = sqlx::query_scalar("SELECT totp_enabled FROM users WHERE id = ?").bind(u.id).fetch_one(&st.db).await?;
    let left: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM recovery_codes WHERE user_id = ? AND used_at IS NULL")
        .bind(u.id)
        .fetch_one(&st.db)
        .await?;
    Ok(Json(json!({ "enabled": enabled != 0, "recovery_remaining": if enabled != 0 { left } else { 0 } })))
}

#[derive(Deserialize)]
pub struct PasswordReq {
    password: String,
}

/// Step 1: generate a secret (not active until confirmed with a valid code).
pub async fn twofa_setup(State(st): State<AppState>, u: AuthUser, Json(req): Json<PasswordReq>) -> ApiResult<Json<Value>> {
    require_password(&st, u.id, &req.password).await?;
    let enabled: i64 = sqlx::query_scalar("SELECT totp_enabled FROM users WHERE id = ?").bind(u.id).fetch_one(&st.db).await?;
    if enabled != 0 {
        return Err(ApiError::conflict("Two-factor authentication is already enabled"));
    }
    let secret = totp::new_secret();
    sqlx::query("UPDATE users SET totp_secret = ?, totp_last_step = 0 WHERE id = ?")
        .bind(st.secrets.encrypt(&secret)?)
        .bind(u.id)
        .execute(&st.db)
        .await?;
    let uri = totp::otpauth_uri(&secret, if u.email.is_empty() { &u.username } else { &u.email }, ISSUER);
    Ok(Json(json!({ "secret": secret, "uri": uri, "qr_svg": totp::qr_svg(&uri) })))
}

#[derive(Deserialize)]
pub struct CodeReq {
    code: String,
}

async fn new_recovery_codes(st: &AppState, user_id: i64) -> anyhow::Result<Vec<String>> {
    let codes: Vec<String> = (0..RECOVERY_COUNT).map(|_| totp::recovery_code()).collect();
    let mut tx = st.db.begin().await?;
    sqlx::query("DELETE FROM recovery_codes WHERE user_id = ?").bind(user_id).execute(&mut *tx).await?;
    for c in &codes {
        sqlx::query("INSERT INTO recovery_codes(user_id, code_hash) VALUES(?, ?)")
            .bind(user_id)
            .bind(sha256_hex(c))
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(codes)
}

/// Step 2: confirm with a code from the app, turn 2FA on and show recovery codes once.
pub async fn twofa_enable(State(st): State<AppState>, u: AuthUser, ClientIp(ip): ClientIp, Json(req): Json<CodeReq>) -> ApiResult<Json<Value>> {
    let row: (Option<String>, i64) = sqlx::query_as("SELECT totp_secret, totp_enabled FROM users WHERE id = ?").bind(u.id).fetch_one(&st.db).await?;
    let (Some(enc), 0) = row else { return Err(ApiError::bad_request("Start the setup first")) };
    let secret = st.secrets.decrypt(&enc)?;
    let Some(step) = totp::verify(&secret, &req.code, now(), 0) else {
        return Err(ApiError::bad_request("That code is not valid. Check the time on your phone and try again."));
    };
    sqlx::query("UPDATE users SET totp_enabled = 1, totp_last_step = ? WHERE id = ?").bind(step).bind(u.id).execute(&st.db).await?;
    let codes = new_recovery_codes(&st, u.id).await?;
    audit(&st.db, Some(u.id), Some(&ip.to_string()), "auth.2fa_enabled", None).await;
    Ok(Json(json!({ "recovery_codes": codes })))
}

#[derive(Deserialize)]
pub struct DisableReq {
    password: String,
    code: String,
}

pub async fn twofa_disable(State(st): State<AppState>, u: AuthUser, ClientIp(ip): ClientIp, Json(req): Json<DisableReq>) -> ApiResult<Json<Value>> {
    require_password(&st, u.id, &req.password).await?;
    if !check_second_factor(&st, u.id, &req.code).await? {
        return Err(ApiError::bad_request("Invalid authentication code"));
    }
    sqlx::query("UPDATE users SET totp_enabled = 0, totp_secret = NULL, totp_last_step = 0 WHERE id = ?").bind(u.id).execute(&st.db).await?;
    sqlx::query("DELETE FROM recovery_codes WHERE user_id = ?").bind(u.id).execute(&st.db).await?;
    audit(&st.db, Some(u.id), Some(&ip.to_string()), "auth.2fa_disabled", None).await;
    Ok(Json(json!({ "ok": true })))
}

pub async fn twofa_recovery(State(st): State<AppState>, u: AuthUser, ClientIp(ip): ClientIp, Json(req): Json<DisableReq>) -> ApiResult<Json<Value>> {
    require_password(&st, u.id, &req.password).await?;
    if !check_second_factor(&st, u.id, &req.code).await? {
        return Err(ApiError::bad_request("Invalid authentication code"));
    }
    let codes = new_recovery_codes(&st, u.id).await?;
    audit(&st.db, Some(u.id), Some(&ip.to_string()), "auth.2fa_recovery_regenerated", None).await;
    Ok(Json(json!({ "recovery_codes": codes })))
}

// ------------------------------------------------------------ audit log

#[derive(Deserialize)]
pub struct AuditQ {
    #[serde(default)]
    limit: Option<i64>,
    #[serde(default)]
    offset: Option<i64>,
    /// Action prefix such as "backup" or "auth.login".
    #[serde(default)]
    action: Option<String>,
    /// Free-text search over action, detail, user and IP.
    #[serde(default)]
    q: Option<String>,
}

pub async fn audit_list(State(st): State<AppState>, _u: AuthUser, Query(q): Query<AuditQ>) -> ApiResult<Json<Value>> {
    let limit = q.limit.unwrap_or(50).clamp(1, 200);
    let offset = q.offset.unwrap_or(0).max(0);
    let esc = |s: &str| s.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_");
    let action = q.action.as_deref().filter(|s| !s.is_empty()).map(|s| format!("{}%", esc(s)));
    let text = q.q.as_deref().filter(|s| !s.is_empty()).map(|s| format!("%{}%", esc(s)));
    let filter = "(?1 IS NULL OR a.action LIKE ?1 ESCAPE '\\')
        AND (?2 IS NULL OR a.action LIKE ?2 ESCAPE '\\' OR a.detail LIKE ?2 ESCAPE '\\' OR a.ip LIKE ?2 ESCAPE '\\' OR u.username LIKE ?2 ESCAPE '\\')";
    let total: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(format!("SELECT COUNT(*) FROM audit_log a LEFT JOIN users u ON u.id = a.user_id WHERE {filter}")))
        .bind(&action)
        .bind(&text)
        .fetch_one(&st.db)
        .await?;
    let rows: Vec<(i64, i64, Option<String>, Option<String>, String, Option<String>)> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT a.id, a.ts, u.username, a.ip, a.action, a.detail FROM audit_log a LEFT JOIN users u ON u.id = a.user_id
         WHERE {filter} ORDER BY a.id DESC LIMIT ?3 OFFSET ?4"
    )))
    .bind(&action)
    .bind(&text)
    .bind(limit)
    .bind(offset)
    .fetch_all(&st.db)
    .await?;
    let items: Vec<Value> = rows
        .into_iter()
        .map(|(id, ts, user, ip, action, detail)| json!({ "id": id, "ts": ts, "user": user, "ip": ip, "action": action, "detail": detail }))
        .collect();
    Ok(Json(json!({ "total": total, "items": items })))
}
