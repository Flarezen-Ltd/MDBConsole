use super::ClientIp;
use crate::auth::AuthUser;
use crate::db::audit;
use crate::error::{ApiError, ApiResult};
use crate::pma::{Status, JOB_KIND};
use crate::state::AppState;
use axum::extract::State;
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};

pub async fn status(State(st): State<AppState>, _u: AuthUser) -> ApiResult<Json<Status>> {
    let job = st.jobs.running_of_kind(JOB_KIND).await?;
    Ok(Json(st.pma.status(job).await))
}

pub async fn install(State(st): State<AppState>, u: AuthUser, ClientIp(ip): ClientIp) -> ApiResult<Json<Value>> {
    if st.mariadb.server_binary().is_none() {
        return Err(ApiError::bad_request("Install MariaDB first"));
    }
    let pma = st.pma.clone();
    let title = if st.pma.installed() { "Reinstall phpMyAdmin" } else { "Install phpMyAdmin" };
    let id = st.jobs.spawn(JOB_KIND, title, true, move |ctx| pma.install(ctx)).await.map_err(|e| ApiError::conflict(e.to_string()))?;
    audit(&st.db, Some(u.id), Some(&ip.to_string()), "pma.install", None).await;
    Ok(Json(json!({ "job_id": id })))
}

pub async fn remove(State(st): State<AppState>, u: AuthUser, ClientIp(ip): ClientIp) -> ApiResult<Json<Value>> {
    let pma = st.pma.clone();
    let id = st.jobs.spawn(JOB_KIND, "Remove phpMyAdmin", true, move |ctx| pma.remove(ctx)).await.map_err(|e| ApiError::conflict(e.to_string()))?;
    audit(&st.db, Some(u.id), Some(&ip.to_string()), "pma.remove", None).await;
    Ok(Json(json!({ "job_id": id })))
}

#[derive(Deserialize)]
pub struct EnabledReq {
    enabled: bool,
}

pub async fn set_enabled(State(st): State<AppState>, u: AuthUser, ClientIp(ip): ClientIp, Json(req): Json<EnabledReq>) -> ApiResult<Json<Value>> {
    st.pma.set_enabled(req.enabled).await.map_err(|e| ApiError::bad_request(e.to_string()))?;
    audit(&st.db, Some(u.id), Some(&ip.to_string()), if req.enabled { "pma.enable" } else { "pma.disable" }, None).await;
    Ok(Json(json!({ "ok": true })))
}

/// Create a one-time sign-on link.
pub async fn sso(State(st): State<AppState>, u: AuthUser, ClientIp(ip): ClientIp) -> ApiResult<Json<Value>> {
    let token = st.pma.create_sso().await.map_err(|e| ApiError::bad_request(format!("{e:#}")))?;
    audit(&st.db, Some(u.id), Some(&ip.to_string()), "pma.sso", None).await;
    Ok(Json(json!({ "url": format!("/pma/{}?token={token}", crate::pma::templates::SIGNON_SCRIPT) })))
}

pub async fn signout_all(State(st): State<AppState>, u: AuthUser, ClientIp(ip): ClientIp) -> ApiResult<Json<Value>> {
    let n = st.pma.drop_all_temp_users().await?;
    audit(&st.db, Some(u.id), Some(&ip.to_string()), "pma.signout_all", Some(&format!("{n} accounts"))).await;
    Ok(Json(json!({ "removed": n })))
}
