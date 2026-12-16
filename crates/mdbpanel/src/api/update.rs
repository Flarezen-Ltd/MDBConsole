use super::ClientIp;
use crate::auth::AuthUser;
use crate::db::audit;
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use crate::update::{self, UpdateInfo, JOB_KIND};
use axum::extract::State;
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Deserialize)]
pub struct CheckQ {
    #[serde(default)]
    refresh: bool,
}

pub async fn check(State(st): State<AppState>, _u: AuthUser, axum::extract::Query(q): axum::extract::Query<CheckQ>) -> ApiResult<Json<Value>> {
    let info: UpdateInfo = update::check(&st, q.refresh).await;
    let job = st.jobs.running_of_kind(JOB_KIND).await?;
    let mut v = serde_json::to_value(info).unwrap_or_default();
    v["active_job"] = json!(job);
    Ok(Json(v))
}

#[derive(Deserialize)]
pub struct ConfigReq {
    repo: String,
    /// None = keep the stored token, "" = remove it.
    #[serde(default)]
    token: Option<String>,
}

pub async fn config(State(st): State<AppState>, u: AuthUser, ClientIp(ip): ClientIp, Json(req): Json<ConfigReq>) -> ApiResult<Json<Value>> {
    update::save_config(&st, &req.repo, req.token.as_deref()).await.map_err(|e| ApiError::bad_request(e.to_string()))?;
    audit(&st.db, Some(u.id), Some(&ip.to_string()), "update.config", Some(req.repo.trim())).await;
    Ok(Json(json!({ "ok": true })))
}

pub async fn apply(State(st): State<AppState>, u: AuthUser, ClientIp(ip): ClientIp) -> ApiResult<Json<Value>> {
    let st2 = st.clone();
    let id = st
        .jobs
        .spawn(JOB_KIND, "Update panel", true, move |ctx| async move {
            update::apply(&st2, &ctx).await?;
            update::restart_soon();
            Ok(())
        })
        .await
        .map_err(|e| ApiError::conflict(e.to_string()))?;
    audit(&st.db, Some(u.id), Some(&ip.to_string()), "update.apply", None).await;
    Ok(Json(json!({ "job_id": id })))
}

/// The person has read what is new after an update.
pub async fn seen(State(st): State<AppState>, _u: AuthUser) -> ApiResult<Json<Value>> {
    update::dismiss_whats_new(&st).await?;
    Ok(Json(json!({ "ok": true })))
}
