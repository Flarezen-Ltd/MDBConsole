use super::ClientIp;
use crate::auth::AuthUser;
use crate::db::audit;
use crate::error::{ApiError, ApiResult};
use crate::mariadb::accounts;
use crate::state::AppState;
use axum::extract::{Path, State};
use axum::Json;
use serde_json::{json, Value};

fn bad(e: anyhow::Error) -> ApiError {
    ApiError::bad_request(format!("{e:#}"))
}

pub async fn list(State(st): State<AppState>, _u: AuthUser) -> ApiResult<Json<Vec<accounts::Account>>> {
    Ok(Json(accounts::list(&st.mariadb).await?))
}

pub async fn create(
    State(st): State<AppState>,
    u: AuthUser,
    ClientIp(ip): ClientIp,
    Json(req): Json<accounts::CreateReq>,
) -> ApiResult<Json<Value>> {
    accounts::create(&st.mariadb, &req).await.map_err(bad)?;
    let detail = format!("{}@[{}] grants: {}", req.user, req.hosts.join(", "), req.grants.iter().map(|g| format!("{}:{}", g.database, g.privileges.join("+"))).collect::<Vec<_>>().join(", "));
    audit(&st.db, Some(u.id), Some(&ip.to_string()), "user.create", Some(&detail)).await;
    Ok(Json(json!({ "ok": true })))
}

pub async fn update(
    State(st): State<AppState>,
    u: AuthUser,
    ClientIp(ip): ClientIp,
    Path((user, host)): Path<(String, String)>,
    Json(req): Json<accounts::UpdateReq>,
) -> ApiResult<Json<Value>> {
    accounts::update(&st.mariadb, &user, &host, &req).await.map_err(bad)?;
    let mut what = vec![];
    if req.password.is_some() { what.push("password"); }
    if req.grants.is_some() { what.push("grants"); }
    if req.locked.is_some() { what.push("lock"); }
    if req.limits.is_some() { what.push("limits"); }
    if req.require_ssl.is_some() { what.push("ssl"); }
    if req.new_host.is_some() { what.push("host"); }
    audit(&st.db, Some(u.id), Some(&ip.to_string()), "user.update", Some(&format!("{user}@{host}: {}", what.join(", ")))).await;
    Ok(Json(json!({ "ok": true })))
}

pub async fn drop(
    State(st): State<AppState>,
    u: AuthUser,
    ClientIp(ip): ClientIp,
    Path((user, host)): Path<(String, String)>,
) -> ApiResult<Json<Value>> {
    accounts::drop(&st.mariadb, &user, &host).await.map_err(bad)?;
    audit(&st.db, Some(u.id), Some(&ip.to_string()), "user.drop", Some(&format!("{user}@{host}"))).await;
    Ok(Json(json!({ "ok": true })))
}

pub async fn grants(State(st): State<AppState>, _u: AuthUser, Path((user, host)): Path<(String, String)>) -> ApiResult<Json<Vec<String>>> {
    Ok(Json(accounts::show_grants(&st.mariadb, &user, &host).await.map_err(bad)?))
}
