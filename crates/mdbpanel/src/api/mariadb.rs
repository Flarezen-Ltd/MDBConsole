use super::ClientIp;
use crate::auth::AuthUser;
use crate::db::audit;
use crate::error::{ApiError, ApiResult};
use crate::mariadb::{self, install, versions, MariaDbStatus, ServiceAction, JOB_KIND};
use crate::state::AppState;
use axum::extract::{Query, State};
use axum::Json;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Serialize)]
pub struct StatusResp {
    #[serde(flatten)]
    status: MariaDbStatus,
    /// Running install/uninstall job, if any.
    active_job: Option<String>,
    /// Variables saved to config that need a restart to take effect.
    pending_restart: Vec<String>,
}

pub async fn status(State(st): State<AppState>, _u: AuthUser) -> ApiResult<Json<StatusResp>> {
    let status = st.mariadb.status().await;
    let active_job = st.jobs.running_of_kind(JOB_KIND).await?;
    let pending_restart = if status.server.is_some() { mariadb::variables::pending_names(&st.db, &st.mariadb).await } else { vec![] };
    Ok(Json(StatusResp { status, active_job, pending_restart }))
}

#[derive(Deserialize)]
pub struct VersionsQ {
    #[serde(default)]
    refresh: bool,
}

pub async fn versions(State(st): State<AppState>, _u: AuthUser, Query(q): Query<VersionsQ>) -> ApiResult<Json<Vec<versions::VersionInfo>>> {
    Ok(Json(st.mariadb.versions.get(&st.os, q.refresh).await?))
}

#[derive(Deserialize)]
pub struct InstallReq {
    version: String,
}

pub async fn install(
    State(st): State<AppState>,
    u: AuthUser,
    ClientIp(ip): ClientIp,
    Json(req): Json<InstallReq>,
) -> ApiResult<Json<Value>> {
    if !versions::is_valid_major(&req.version) {
        return Err(ApiError::bad_request("Invalid version"));
    }
    if !st.os.supported {
        return Err(ApiError::bad_request(format!("{} is not a supported OS", st.os.pretty_name)));
    }
    let list = st.mariadb.versions.get(&st.os, false).await?;
    match list.iter().find(|v| v.id == req.version) {
        Some(v) if v.available => {}
        Some(_) => return Err(ApiError::bad_request(format!("MariaDB {} has no packages for {}", req.version, st.os.pretty_name))),
        None => return Err(ApiError::bad_request("Unknown MariaDB version")),
    }
    if st.mariadb.server_binary().is_some() {
        return Err(ApiError::conflict("MariaDB is already installed"));
    }
    let (mdb, db, version) = (st.mariadb.clone(), st.db.clone(), req.version.clone());
    let id = st
        .jobs
        .spawn(JOB_KIND, &format!("Install MariaDB {}", req.version), true, move |ctx| install::install(ctx, mdb, db, version))
        .await
        .map_err(|e| ApiError::conflict(e.to_string()))?;
    audit(&st.db, Some(u.id), Some(&ip.to_string()), "mariadb.install", Some(&req.version)).await;
    Ok(Json(json!({ "job_id": id })))
}

#[derive(Deserialize)]
pub struct UninstallReq {
    /// Must equal "uninstall" — guards against accidental calls.
    confirm: String,
    #[serde(default)]
    purge_data: bool,
}

pub async fn uninstall(
    State(st): State<AppState>,
    u: AuthUser,
    ClientIp(ip): ClientIp,
    Json(req): Json<UninstallReq>,
) -> ApiResult<Json<Value>> {
    if req.confirm != "uninstall" {
        return Err(ApiError::bad_request("Confirmation text does not match"));
    }
    let (mdb, db, purge) = (st.mariadb.clone(), st.db.clone(), req.purge_data);
    let title = if purge { "Uninstall MariaDB (delete data)" } else { "Uninstall MariaDB (keep data)" };
    let id = st
        .jobs
        .spawn(JOB_KIND, title, true, move |ctx| install::uninstall(ctx, mdb, db, purge))
        .await
        .map_err(|e| ApiError::conflict(e.to_string()))?;
    audit(&st.db, Some(u.id), Some(&ip.to_string()), "mariadb.uninstall", Some(if purge { "purge" } else { "keep-data" })).await;
    Ok(Json(json!({ "job_id": id })))
}

#[derive(Deserialize)]
pub struct ServiceReq {
    action: ServiceAction,
}

pub async fn service(
    State(st): State<AppState>,
    u: AuthUser,
    ClientIp(ip): ClientIp,
    Json(req): Json<ServiceReq>,
) -> ApiResult<Json<Value>> {
    if st.mariadb.server_binary().is_none() {
        return Err(ApiError::bad_request("MariaDB is not installed"));
    }
    if let Some(job) = st.jobs.running_of_kind(JOB_KIND).await? {
        return Err(ApiError::conflict(format!("An install/uninstall job is running ({job})")));
    }
    st.mariadb.reset_pool().await;
    let result = mariadb::service_control(req.action).await;
    audit(
        &st.db,
        Some(u.id),
        Some(&ip.to_string()),
        &format!("mariadb.{}", req.action.as_str()),
        result.as_ref().err().map(|e| e.to_string()).as_deref(),
    )
    .await;
    result.map_err(|e| ApiError::new(axum::http::StatusCode::BAD_GATEWAY, format!("{e:#}")))?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
pub struct LogsQ {
    lines: Option<u32>,
}

pub async fn logs(State(_st): State<AppState>, _u: AuthUser, Query(q): Query<LogsQ>) -> ApiResult<Json<Value>> {
    let text = mariadb::journal(q.lines.unwrap_or(200)).await.unwrap_or_else(|e| format!("Unable to read journal: {e:#}"));
    Ok(Json(json!({ "text": text })))
}

// ---------------------------------------------------------------- monitoring

pub async fn processlist(State(st): State<AppState>, _u: AuthUser) -> ApiResult<Json<Vec<mariadb::monitor::Process>>> {
    Ok(Json(mariadb::monitor::processlist(&st.mariadb).await?))
}

#[derive(Deserialize)]
pub struct KillReq {
    id: u64,
    /// true = KILL CONNECTION, false = KILL QUERY
    #[serde(default)]
    connection: bool,
}

pub async fn kill(
    State(st): State<AppState>,
    u: AuthUser,
    ClientIp(ip): ClientIp,
    Json(req): Json<KillReq>,
) -> ApiResult<Json<Value>> {
    mariadb::monitor::kill(&st.mariadb, req.id, req.connection).await?;
    let what = if req.connection { "connection" } else { "query" };
    audit(&st.db, Some(u.id), Some(&ip.to_string()), "mariadb.kill", Some(&format!("{what} {}", req.id))).await;
    Ok(Json(json!({ "ok": true })))
}

pub async fn global_status(State(st): State<AppState>, _u: AuthUser) -> ApiResult<Json<Vec<mariadb::monitor::StatusVar>>> {
    Ok(Json(mariadb::monitor::global_status(&st.mariadb).await?))
}

pub async fn innodb_status(State(st): State<AppState>, _u: AuthUser) -> ApiResult<Json<Value>> {
    Ok(Json(json!({ "text": mariadb::monitor::innodb_status(&st.mariadb).await? })))
}

pub async fn slowlog(State(st): State<AppState>, _u: AuthUser) -> ApiResult<Json<mariadb::slowlog::SlowReport>> {
    Ok(Json(mariadb::slowlog::report(&st.mariadb).await?))
}

pub async fn slowlog_settings(
    State(st): State<AppState>,
    u: AuthUser,
    ClientIp(ip): ClientIp,
    Json(req): Json<mariadb::slowlog::SlowSettings>,
) -> ApiResult<Json<mariadb::slowlog::SlowSettings>> {
    mariadb::slowlog::update(&st.db, &st.mariadb, Some(u.id), &req).await.map_err(|e| ApiError::bad_request(format!("{e:#}")))?;
    audit(
        &st.db,
        Some(u.id),
        Some(&ip.to_string()),
        "mariadb.slowlog_settings",
        Some(&format!("enabled={} long_query_time={}", req.enabled, req.long_query_time)),
    )
    .await;
    Ok(Json(mariadb::slowlog::settings(&st.mariadb).await?))
}

pub async fn slowlog_clear(State(st): State<AppState>, u: AuthUser, ClientIp(ip): ClientIp) -> ApiResult<Json<Value>> {
    mariadb::slowlog::clear(&st.mariadb).await?;
    audit(&st.db, Some(u.id), Some(&ip.to_string()), "mariadb.slowlog_clear", None).await;
    Ok(Json(json!({ "ok": true })))
}
