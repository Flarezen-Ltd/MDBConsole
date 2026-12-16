//! People and roles: create accounts, assign roles, reset access.

use super::ClientIp;
use crate::auth::{self, AuthUser};
use crate::db::audit;
use crate::error::{ApiError, ApiResult};
use crate::perms::{self, CATALOGUE};
use crate::state::AppState;
use crate::util::{now, random_password};
use axum::extract::{Path, State};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::SqlitePool;

fn bad(m: impl Into<String>) -> ApiError {
    ApiError::bad_request(m)
}

fn parse_perms(s: &str) -> Vec<String> {
    serde_json::from_str(s).unwrap_or_default()
}

/// Users who can still run the team: active, and holding "*" or users.manage.
async fn active_managers(db: &SqlitePool, excluding: Option<i64>) -> ApiResult<i64> {
    let rows: Vec<(i64, String)> = sqlx::query_as("SELECT u.id, r.permissions FROM users u JOIN roles r ON r.id = u.role_id WHERE u.disabled = 0").fetch_all(db).await?;
    Ok(rows.into_iter().filter(|(id, p)| Some(*id) != excluding && perms::has(&parse_perms(p), "users.manage")).count() as i64)
}

async fn role_perms(db: &SqlitePool, role_id: i64) -> ApiResult<(String, Vec<String>)> {
    let r: Option<(String, String)> = sqlx::query_as("SELECT name, permissions FROM roles WHERE id = ?").bind(role_id).fetch_optional(db).await?;
    r.map(|(n, p)| (n, parse_perms(&p))).ok_or_else(|| bad("That role does not exist"))
}

fn valid_username(u: &str) -> bool {
    let b = u.as_bytes();
    (3..=32).contains(&b.len()) && b[0].is_ascii_alphanumeric() && b.iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'.' | b'_' | b'-'))
}

fn valid_email(e: &str) -> bool {
    e.is_empty() || (e.len() <= 254 && !e.contains(char::is_whitespace) && e.split_once('@').is_some_and(|(l, d)| !l.is_empty() && d.contains('.')))
}

// ------------------------------------------------------------ users

pub async fn users(State(st): State<AppState>, _u: AuthUser) -> ApiResult<Json<Value>> {
    type Row = (i64, String, String, String, i64, String, i64, i64, Option<i64>, i64, i64, i64);
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT u.id, u.username, u.full_name, u.email, u.role_id, r.name, u.disabled, u.must_change_password, u.last_login_at, u.created_at, u.totp_enabled,
                (SELECT COUNT(*) FROM sessions s WHERE s.user_id = u.id AND s.expires_at > ?)
         FROM users u JOIN roles r ON r.id = u.role_id ORDER BY lower(u.username)",
    )
    .bind(now())
    .fetch_all(&st.db)
    .await?;
    Ok(Json(json!(rows
        .into_iter()
        .map(|(id, username, full_name, email, role_id, role, disabled, must_change, last_login, created, totp, sessions)| json!({
            "id": id, "username": username, "full_name": full_name, "email": email, "role_id": role_id, "role": role,
            "disabled": disabled != 0, "must_change_password": must_change != 0, "last_login_at": last_login,
            "created_at": created, "totp_enabled": totp != 0, "active_sessions": sessions,
        }))
        .collect::<Vec<_>>())))
}

#[derive(Deserialize)]
pub struct CreateUser {
    username: String,
    #[serde(default)]
    full_name: String,
    #[serde(default)]
    email: String,
    role_id: i64,
    /// Leave empty to generate one (shown once).
    #[serde(default)]
    password: String,
}

pub async fn create_user(State(st): State<AppState>, a: AuthUser, ClientIp(ip): ClientIp, Json(req): Json<CreateUser>) -> ApiResult<Json<Value>> {
    let username = req.username.trim().to_lowercase();
    if !valid_username(&username) {
        return Err(bad("Username must be 3–32 characters: lowercase letters, digits, '.', '_' or '-'"));
    }
    if !valid_email(req.email.trim()) || req.full_name.chars().count() > 80 {
        return Err(bad("Check the name and email address"));
    }
    let (_, rp) = role_perms(&st.db, req.role_id).await?;
    if !perms::can_grant(&a.permissions, &rp) {
        return Err(ApiError::forbidden("You can't give someone a role with more access than you have"));
    }
    let exists: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users WHERE lower(username) = ?").bind(&username).fetch_one(&st.db).await?;
    if exists > 0 {
        return Err(ApiError::conflict("That username is taken"));
    }
    let generated = req.password.is_empty();
    let password = if generated { random_password(16) } else { req.password.clone() };
    if password.len() < 10 {
        return Err(bad("Password must be at least 10 characters"));
    }
    let id = sqlx::query("INSERT INTO users(username, password_hash, created_at, role_id, full_name, email, must_change_password, created_by) VALUES(?,?,?,?,?,?,1,?)")
        .bind(&username)
        .bind(auth::hash_password(&password)?)
        .bind(now())
        .bind(req.role_id)
        .bind(req.full_name.trim())
        .bind(req.email.trim())
        .bind(a.id)
        .execute(&st.db)
        .await?
        .last_insert_rowid();
    audit(&st.db, Some(a.id), Some(&ip.to_string()), "team.user_create", Some(&format!("{username} ({})", role_name_of(&st.db, req.role_id).await))).await;
    Ok(Json(json!({ "id": id, "username": username, "password": generated.then_some(password) })))
}

async fn role_name_of(db: &SqlitePool, id: i64) -> String {
    sqlx::query_scalar("SELECT name FROM roles WHERE id = ?").bind(id).fetch_optional(db).await.ok().flatten().unwrap_or_default()
}

/// (username, role permissions, disabled) of a user; refuses if `actor` may not touch them.
async fn target(st: &AppState, actor: &AuthUser, id: i64) -> ApiResult<(String, Vec<String>, bool)> {
    let r: Option<(String, String, i64)> = sqlx::query_as("SELECT u.username, r.permissions, u.disabled FROM users u JOIN roles r ON r.id = u.role_id WHERE u.id = ?").bind(id).fetch_optional(&st.db).await?;
    let (name, p, disabled) = r.ok_or_else(|| ApiError::not_found("User not found"))?;
    let p = parse_perms(&p);
    if id != actor.id && !perms::can_grant(&actor.permissions, &p) {
        return Err(ApiError::forbidden("This person has more access than you, so you can't change their account"));
    }
    Ok((name, p, disabled != 0))
}

#[derive(Deserialize)]
pub struct UpdateUser {
    #[serde(default)]
    full_name: Option<String>,
    #[serde(default)]
    email: Option<String>,
    #[serde(default)]
    role_id: Option<i64>,
    #[serde(default)]
    disabled: Option<bool>,
}

pub async fn update_user(State(st): State<AppState>, a: AuthUser, ClientIp(ip): ClientIp, Path(id): Path<i64>, Json(req): Json<UpdateUser>) -> ApiResult<Json<Value>> {
    let (name, cur_perms, _) = target(&st, &a, id).await?;
    let mut changes = Vec::new();

    if let Some(n) = &req.full_name {
        if n.chars().count() > 80 {
            return Err(bad("Name is too long"));
        }
        sqlx::query("UPDATE users SET full_name = ? WHERE id = ?").bind(n.trim()).bind(id).execute(&st.db).await?;
    }
    if let Some(e) = &req.email {
        if !valid_email(e.trim()) {
            return Err(bad("That email address does not look right"));
        }
        sqlx::query("UPDATE users SET email = ? WHERE id = ?").bind(e.trim()).bind(id).execute(&st.db).await?;
    }
    let keeps_manage = |p: &[String]| perms::has(p, "users.manage");
    if let Some(role_id) = req.role_id {
        let (rname, rp) = role_perms(&st.db, role_id).await?;
        if id == a.id && role_id != a.role_id {
            return Err(bad("You can't change your own role. Ask another administrator."));
        }
        if !perms::can_grant(&a.permissions, &rp) {
            return Err(ApiError::forbidden("You can't give someone a role with more access than you have"));
        }
        if keeps_manage(&cur_perms) && !keeps_manage(&rp) && active_managers(&st.db, Some(id)).await? == 0 {
            return Err(ApiError::conflict("At least one active administrator must remain"));
        }
        sqlx::query("UPDATE users SET role_id = ? WHERE id = ?").bind(role_id).bind(id).execute(&st.db).await?;
        // A different role changes what the person may do: end their sessions so it applies now.
        sqlx::query("DELETE FROM sessions WHERE user_id = ?").bind(id).execute(&st.db).await?;
        changes.push(format!("role → {rname}"));
    }
    if let Some(d) = req.disabled {
        if d {
            if id == a.id {
                return Err(bad("You can't disable your own account"));
            }
            if keeps_manage(&cur_perms) && active_managers(&st.db, Some(id)).await? == 0 {
                return Err(ApiError::conflict("At least one active administrator must remain"));
            }
            sqlx::query("DELETE FROM sessions WHERE user_id = ?").bind(id).execute(&st.db).await?;
        }
        sqlx::query("UPDATE users SET disabled = ? WHERE id = ?").bind(d as i64).bind(id).execute(&st.db).await?;
        changes.push(if d { "disabled".into() } else { "enabled".into() });
    }
    audit(&st.db, Some(a.id), Some(&ip.to_string()), "team.user_update", Some(&format!("{name}: {}", if changes.is_empty() { "profile".into() } else { changes.join(", ") }))).await;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
pub struct ResetPassword {
    #[serde(default)]
    password: String,
}

pub async fn reset_password(State(st): State<AppState>, a: AuthUser, ClientIp(ip): ClientIp, Path(id): Path<i64>, Json(req): Json<ResetPassword>) -> ApiResult<Json<Value>> {
    let (name, _, _) = target(&st, &a, id).await?;
    if id == a.id {
        return Err(bad("Change your own password under Settings"));
    }
    let generated = req.password.is_empty();
    let password = if generated { random_password(16) } else { req.password };
    if password.len() < 10 {
        return Err(bad("Password must be at least 10 characters"));
    }
    // They must pick their own at next sign-in; existing sessions end now.
    auth::set_password(&st.db, id, &password, true, None).await?;
    audit(&st.db, Some(a.id), Some(&ip.to_string()), "team.password_reset", Some(&name)).await;
    Ok(Json(json!({ "password": generated.then_some(password) })))
}

pub async fn reset_2fa(State(st): State<AppState>, a: AuthUser, ClientIp(ip): ClientIp, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    let (name, _, _) = target(&st, &a, id).await?;
    sqlx::query("UPDATE users SET totp_enabled = 0, totp_secret = NULL, totp_last_step = 0 WHERE id = ?").bind(id).execute(&st.db).await?;
    sqlx::query("DELETE FROM recovery_codes WHERE user_id = ?").bind(id).execute(&st.db).await?;
    audit(&st.db, Some(a.id), Some(&ip.to_string()), "team.2fa_reset", Some(&name)).await;
    Ok(Json(json!({ "ok": true })))
}

pub async fn revoke_sessions(State(st): State<AppState>, a: AuthUser, ClientIp(ip): ClientIp, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    let (name, _, _) = target(&st, &a, id).await?;
    let n = sqlx::query("DELETE FROM sessions WHERE user_id = ?").bind(id).execute(&st.db).await?.rows_affected();
    audit(&st.db, Some(a.id), Some(&ip.to_string()), "team.sessions_revoked", Some(&format!("{name} ({n})"))).await;
    Ok(Json(json!({ "revoked": n })))
}

pub async fn delete_user(State(st): State<AppState>, a: AuthUser, ClientIp(ip): ClientIp, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    let (name, p, disabled) = target(&st, &a, id).await?;
    if id == a.id {
        return Err(bad("You can't delete your own account"));
    }
    if !disabled && perms::has(&p, "users.manage") && active_managers(&st.db, Some(id)).await? == 0 {
        return Err(ApiError::conflict("At least one active administrator must remain"));
    }
    for sql in ["DELETE FROM sessions WHERE user_id = ?", "DELETE FROM recovery_codes WHERE user_id = ?", "DELETE FROM users WHERE id = ?"] {
        sqlx::query(sql).bind(id).execute(&st.db).await?;
    }
    audit(&st.db, Some(a.id), Some(&ip.to_string()), "team.user_delete", Some(&name)).await;
    Ok(Json(json!({ "ok": true })))
}

// ------------------------------------------------------------ roles

pub async fn roles(State(st): State<AppState>, _u: AuthUser) -> ApiResult<Json<Value>> {
    let rows: Vec<(i64, String, String, i64, i64, String, i64)> =
        sqlx::query_as("SELECT r.id, r.name, r.description, r.builtin, r.require_2fa, r.permissions, (SELECT COUNT(*) FROM users u WHERE u.role_id = r.id) FROM roles r ORDER BY r.builtin DESC, r.id").fetch_all(&st.db).await?;
    Ok(Json(json!({
        "roles": rows.into_iter().map(|(id, name, description, builtin, req2fa, p, users)| json!({
            "id": id, "name": name, "description": description, "builtin": builtin != 0, "require_2fa": req2fa != 0, "permissions": parse_perms(&p), "users": users,
        })).collect::<Vec<_>>(),
        "catalogue": CATALOGUE.iter().map(|d| json!({ "id": d.id, "group": d.group, "label": d.label, "description": d.description, "sensitive": d.sensitive })).collect::<Vec<_>>(),
    })))
}

#[derive(Deserialize)]
pub struct RoleInput {
    name: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    permissions: Vec<String>,
    #[serde(default)]
    require_2fa: bool,
}

fn clean_perms(a: &AuthUser, list: &[String]) -> ApiResult<Vec<String>> {
    if let Some(bad_id) = list.iter().find(|p| !perms::is_known(p)) {
        return Err(bad(format!("Unknown permission '{bad_id}'")));
    }
    // Keep the catalogue's order, no duplicates.
    let chosen: Vec<String> = CATALOGUE.iter().filter(|d| list.iter().any(|p| p == d.id)).map(|d| d.id.to_string()).collect();
    if chosen.is_empty() {
        return Err(bad("Choose at least one permission"));
    }
    if !perms::can_grant(&a.permissions, &chosen) {
        return Err(ApiError::forbidden("You can only put permissions into a role that you have yourself"));
    }
    Ok(chosen)
}

fn check_name(r: &RoleInput) -> ApiResult<String> {
    let n = r.name.trim();
    if !(2..=40).contains(&n.chars().count()) || r.description.chars().count() > 300 {
        return Err(bad("Role name must be 2–40 characters; the description up to 300"));
    }
    Ok(n.to_string())
}

pub async fn create_role(State(st): State<AppState>, a: AuthUser, ClientIp(ip): ClientIp, Json(req): Json<RoleInput>) -> ApiResult<Json<Value>> {
    let name = check_name(&req)?;
    let chosen = clean_perms(&a, &req.permissions)?;
    let exists: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM roles WHERE lower(name) = lower(?)").bind(&name).fetch_one(&st.db).await?;
    if exists > 0 {
        return Err(ApiError::conflict("A role with that name exists"));
    }
    let id = sqlx::query("INSERT INTO roles(name, description, builtin, require_2fa, permissions, created_at) VALUES(?,?,0,?,?,?)")
        .bind(&name)
        .bind(req.description.trim())
        .bind(req.require_2fa as i64)
        .bind(serde_json::to_string(&chosen)?)
        .bind(now())
        .execute(&st.db)
        .await?
        .last_insert_rowid();
    audit(&st.db, Some(a.id), Some(&ip.to_string()), "team.role_create", Some(&name)).await;
    Ok(Json(json!({ "id": id })))
}

pub async fn update_role(State(st): State<AppState>, a: AuthUser, ClientIp(ip): ClientIp, Path(id): Path<i64>, Json(req): Json<RoleInput>) -> ApiResult<Json<Value>> {
    let cur: Option<(String, i64, String)> = sqlx::query_as("SELECT name, builtin, permissions FROM roles WHERE id = ?").bind(id).fetch_optional(&st.db).await?;
    let (cur_name, builtin, cur_perms) = cur.ok_or_else(|| ApiError::not_found("Role not found"))?;
    if builtin != 0 {
        // Built-in roles keep their permissions; the only knob is whether they demand 2FA.
        sqlx::query("UPDATE roles SET require_2fa = ? WHERE id = ?").bind(req.require_2fa as i64).bind(id).execute(&st.db).await?;
        audit(&st.db, Some(a.id), Some(&ip.to_string()), "team.role_update", Some(&format!("{cur_name}: require 2FA = {}", req.require_2fa))).await;
        return Ok(Json(json!({ "ok": true })));
    }
    if !perms::can_grant(&a.permissions, &parse_perms(&cur_perms)) {
        return Err(ApiError::forbidden("This role has more access than you, so you can't change it"));
    }
    let name = check_name(&req)?;
    let chosen = clean_perms(&a, &req.permissions)?;
    let dup: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM roles WHERE lower(name) = lower(?) AND id != ?").bind(&name).bind(id).fetch_one(&st.db).await?;
    if dup > 0 {
        return Err(ApiError::conflict("A role with that name exists"));
    }
    // Do not strip the team-management right from the last people who hold it.
    if perms::has(&parse_perms(&cur_perms), "users.manage") && !chosen.iter().any(|p| p == "users.manage") {
        let holders: Vec<(i64,)> = sqlx::query_as("SELECT u.id FROM users u WHERE u.role_id = ? AND u.disabled = 0").bind(id).fetch_all(&st.db).await?;
        let others = active_managers(&st.db, None).await? - holders.len() as i64;
        if !holders.is_empty() && others <= 0 {
            return Err(ApiError::conflict("At least one active administrator must remain"));
        }
    }
    sqlx::query("UPDATE roles SET name = ?, description = ?, permissions = ?, require_2fa = ? WHERE id = ?")
        .bind(&name)
        .bind(req.description.trim())
        .bind(serde_json::to_string(&chosen)?)
        .bind(req.require_2fa as i64)
        .bind(id)
        .execute(&st.db)
        .await?;
    // People holding this role get the new rights (or lose them) immediately.
    sqlx::query("DELETE FROM sessions WHERE user_id IN (SELECT id FROM users WHERE role_id = ?)").bind(id).execute(&st.db).await?;
    audit(&st.db, Some(a.id), Some(&ip.to_string()), "team.role_update", Some(&name)).await;
    Ok(Json(json!({ "ok": true })))
}

pub async fn delete_role(State(st): State<AppState>, a: AuthUser, ClientIp(ip): ClientIp, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    let r: Option<(String, i64)> = sqlx::query_as("SELECT name, builtin FROM roles WHERE id = ?").bind(id).fetch_optional(&st.db).await?;
    let (name, builtin) = r.ok_or_else(|| ApiError::not_found("Role not found"))?;
    if builtin != 0 {
        return Err(ApiError::conflict("Built-in roles can't be deleted"));
    }
    let used: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users WHERE role_id = ?").bind(id).fetch_one(&st.db).await?;
    if used > 0 {
        return Err(ApiError::conflict(format!("{used} {} still have this role. Move them to another role first.", if used == 1 { "person" } else { "people" })));
    }
    sqlx::query("DELETE FROM roles WHERE id = ?").bind(id).execute(&st.db).await?;
    audit(&st.db, Some(a.id), Some(&ip.to_string()), "team.role_delete", Some(&name)).await;
    Ok(Json(json!({ "ok": true })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn usernames() {
        assert!(valid_username("alice"));
        assert!(valid_username("a.b-c_9"));
        assert!(!valid_username("Al"));
        assert!(!valid_username("-bad"));
        assert!(!valid_username("has space"));
        assert!(!valid_username("UPPER"));
        assert!(!valid_username(&"x".repeat(33)));
    }

    #[test]
    fn emails() {
        assert!(valid_email(""));
        assert!(valid_email("a@example.com"));
        assert!(!valid_email("a@b"));
        assert!(!valid_email("a b@example.com"));
    }
}
