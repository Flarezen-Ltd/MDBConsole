use super::ClientIp;
use crate::auth::AuthUser;
use crate::cluster::{self, replication, Token};
use crate::db::audit;
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use axum::body::Body;
use axum::extract::{Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::Response;
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};

fn bad(e: anyhow::Error) -> ApiError {
    ApiError::bad_request(format!("{e:#}"))
}

pub async fn replication_status(State(st): State<AppState>, _u: AuthUser) -> ApiResult<Json<Value>> {
    let mut v = replication::status(&st).await.map_err(bad)?;
    v["active_job"] = json!(st.jobs.running_of_kind(replication::JOB_KIND).await?);
    v["address_guess"] = json!(cluster::guess_address());
    Ok(Json(v))
}

#[derive(Deserialize)]
pub struct TokenReq {
    purpose: String,
    #[serde(default)]
    address: Option<String>,
}

/// Create a one-time token that lets another server pair with this one.
pub async fn create_token(State(st): State<AppState>, u: AuthUser, ClientIp(ip): ClientIp, Json(req): Json<TokenReq>) -> ApiResult<Json<Value>> {
    if !matches!(req.purpose.as_str(), "replica" | "galera") {
        return Err(ApiError::bad_request("purpose must be replica or galera"));
    }
    if st.mariadb.server_binary().is_none() {
        return Err(ApiError::bad_request("Install MariaDB first"));
    }
    let address = req.address.filter(|a| !a.trim().is_empty()).or_else(cluster::guess_address).ok_or_else(|| ApiError::bad_request("Enter this server's public address"))?;
    let token = cluster::create_token(&st, &req.purpose, &address).await.map_err(bad)?;
    audit(&st.db, Some(u.id), Some(&ip.to_string()), "cluster.token", Some(&req.purpose)).await;
    Ok(Json(json!({ "token": token, "address": address, "expires_in": cluster::JOIN_TTL_SECS })))
}

#[derive(Deserialize)]
pub struct ConnectReq {
    token: String,
    confirm: String,
}

pub async fn replica_connect(State(st): State<AppState>, u: AuthUser, ClientIp(ip): ClientIp, Json(req): Json<ConnectReq>) -> ApiResult<Json<Value>> {
    if req.confirm != "replicate" {
        return Err(ApiError::bad_request("Type 'replicate' to confirm"));
    }
    if cluster::role(&st).await == "galera" {
        return Err(ApiError::bad_request("This server is part of a Galera cluster"));
    }
    let token = Token::decode(&req.token).map_err(bad)?;
    if token.p != "replica" {
        return Err(ApiError::bad_request("This token was created for a different purpose"));
    }
    let st2 = st.clone();
    let id = st
        .jobs
        .spawn(replication::JOB_KIND, "Connect as replica", true, move |ctx| replication::connect(st2, ctx, token))
        .await
        .map_err(|e| ApiError::conflict(e.to_string()))?;
    audit(&st.db, Some(u.id), Some(&ip.to_string()), "cluster.replica_connect", None).await;
    Ok(Json(json!({ "job_id": id })))
}

pub async fn replica_stop(State(st): State<AppState>, u: AuthUser, ClientIp(ip): ClientIp) -> ApiResult<Json<Value>> {
    replication::stop(&st).await.map_err(bad)?;
    audit(&st.db, Some(u.id), Some(&ip.to_string()), "cluster.replica_stop", None).await;
    Ok(Json(json!({ "ok": true })))
}

pub async fn replica_start(State(st): State<AppState>, u: AuthUser, ClientIp(ip): ClientIp) -> ApiResult<Json<Value>> {
    replication::start(&st).await.map_err(bad)?;
    audit(&st.db, Some(u.id), Some(&ip.to_string()), "cluster.replica_start", None).await;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
pub struct ConfirmReq {
    confirm: String,
}

pub async fn replica_promote(State(st): State<AppState>, u: AuthUser, ClientIp(ip): ClientIp, Json(req): Json<ConfirmReq>) -> ApiResult<Json<Value>> {
    if req.confirm != "promote" {
        return Err(ApiError::bad_request("Type 'promote' to confirm"));
    }
    replication::promote(&st).await.map_err(bad)?;
    audit(&st.db, Some(u.id), Some(&ip.to_string()), "cluster.replica_promote", None).await;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
pub struct RevokeReq {
    user: String,
    host: String,
}

pub async fn revoke(State(st): State<AppState>, u: AuthUser, ClientIp(ip): ClientIp, Json(req): Json<RevokeReq>) -> ApiResult<Json<Value>> {
    replication::revoke(&st, &req.user, &req.host).await.map_err(bad)?;
    audit(&st.db, Some(u.id), Some(&ip.to_string()), "cluster.revoke", Some(&format!("{}@{}", req.user, req.host))).await;
    Ok(Json(json!({ "ok": true })))
}

// ------------------------------------------------------------ node-to-node (token authenticated)

fn bearer(headers: &HeaderMap) -> Option<&str> {
    headers.get(header::AUTHORIZATION)?.to_str().ok()?.strip_prefix("Bearer ")
}

fn denied(st: &AppState, ip: std::net::IpAddr) -> ApiError {
    st.limiter.record_failure(ip);
    ApiError::new(StatusCode::UNAUTHORIZED, "Invalid or expired pairing token")
}

#[derive(Deserialize)]
pub struct JoinReq {
    purpose: String,
}

pub async fn node_join(State(st): State<AppState>, ClientIp(ip): ClientIp, headers: HeaderMap, Json(req): Json<JoinReq>) -> ApiResult<Json<Value>> {
    if let Some(secs) = st.limiter.blocked(ip) {
        return Err(ApiError::too_many(format!("Too many failed attempts. Try again in {secs} seconds.")));
    }
    let secret = bearer(&headers).ok_or_else(|| denied(&st, ip))?;
    if !cluster::check_secret(&st, secret, &req.purpose, true).await {
        audit(&st.db, None, Some(&ip.to_string()), "cluster.join_denied", Some(&req.purpose)).await;
        return Err(denied(&st, ip));
    }
    match req.purpose.as_str() {
        "replica" => {
            let info = replication::join(&st, ip).await.map_err(bad)?;
            audit(&st.db, None, Some(&ip.to_string()), "cluster.replica_joined", Some(&info.user)).await;
            Ok(Json(serde_json::to_value(info).unwrap_or_default()))
        }
        "galera" => {
            let info = cluster::galera::join(&st, ip).await.map_err(bad)?;
            audit(&st.db, None, Some(&ip.to_string()), "cluster.galera_joined", None).await;
            Ok(Json(info))
        }
        _ => Err(ApiError::bad_request("unknown purpose")),
    }
}

#[derive(Deserialize)]
pub struct SnapshotQ {
    part: String,
    ticket: String,
}

pub async fn node_snapshot(State(st): State<AppState>, ClientIp(ip): ClientIp, Query(q): Query<SnapshotQ>) -> ApiResult<Response> {
    if let Some(secs) = st.limiter.blocked(ip) {
        return Err(ApiError::too_many(format!("Too many failed attempts. Try again in {secs} seconds.")));
    }
    if !cluster::check_secret(&st, &q.ticket, "snapshot", false).await {
        return Err(denied(&st, ip));
    }
    let args = replication::dump_args(&st, &q.part).await.map_err(bad)?;
    let mut child = tokio::process::Command::new("mariadb-dump")
        .args(&args)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| ApiError::bad_request(format!("cannot start mariadb-dump: {e}")))?;
    let stdout = child.stdout.take().ok_or_else(|| ApiError::bad_request("no dump output"))?;
    tokio::spawn(async move {
        let _ = child.wait().await;
    });
    audit(&st.db, None, Some(&ip.to_string()), "cluster.snapshot", Some(&q.part)).await;
    Ok(Response::builder()
        .header(header::CONTENT_TYPE, "application/sql")
        .header(header::CACHE_CONTROL, "no-store")
        .body(Body::from_stream(tokio_util::io::ReaderStream::new(stdout)))
        .map_err(|e| ApiError::bad_request(e.to_string()))?)
}

// ------------------------------------------------------------ Galera

pub async fn galera_status(State(st): State<AppState>, _u: AuthUser) -> ApiResult<Json<Value>> {
    let mut v = cluster::galera::status(&st).await.map_err(bad)?;
    v["active_job"] = json!(st.jobs.running_of_kind(cluster::galera::JOB_KIND).await?);
    v["address_guess"] = json!(cluster::guess_address());
    Ok(Json(v))
}

#[derive(Deserialize)]
pub struct BootstrapReq {
    cluster_name: String,
    address: String,
    confirm: String,
}

pub async fn galera_bootstrap(State(st): State<AppState>, u: AuthUser, ClientIp(ip): ClientIp, Json(req): Json<BootstrapReq>) -> ApiResult<Json<Value>> {
    if req.confirm != "bootstrap" {
        return Err(ApiError::bad_request("Type 'bootstrap' to confirm"));
    }
    if cluster::role(&st).await != "standalone" {
        return Err(ApiError::bad_request("This server already takes part in replication or a cluster"));
    }
    let st2 = st.clone();
    let id = st
        .jobs
        .spawn(cluster::galera::JOB_KIND, "Create Galera cluster", true, move |ctx| cluster::galera::bootstrap(st2, ctx, req.cluster_name, req.address))
        .await
        .map_err(|e| ApiError::conflict(e.to_string()))?;
    audit(&st.db, Some(u.id), Some(&ip.to_string()), "cluster.galera_bootstrap", None).await;
    Ok(Json(json!({ "job_id": id })))
}

#[derive(Deserialize)]
pub struct GaleraJoinReq {
    token: String,
    confirm: String,
}

pub async fn galera_join(State(st): State<AppState>, u: AuthUser, ClientIp(ip): ClientIp, Json(req): Json<GaleraJoinReq>) -> ApiResult<Json<Value>> {
    if req.confirm != "join" {
        return Err(ApiError::bad_request("Type 'join' to confirm"));
    }
    if cluster::role(&st).await != "standalone" {
        return Err(ApiError::bad_request("This server already takes part in replication or a cluster"));
    }
    let token = Token::decode(&req.token).map_err(bad)?;
    if token.p != "galera" {
        return Err(ApiError::bad_request("This token was not created for joining a Galera cluster"));
    }
    let st2 = st.clone();
    let id = st
        .jobs
        .spawn(cluster::galera::JOB_KIND, "Join Galera cluster", true, move |ctx| cluster::galera::join_cluster(st2, ctx, token))
        .await
        .map_err(|e| ApiError::conflict(e.to_string()))?;
    audit(&st.db, Some(u.id), Some(&ip.to_string()), "cluster.galera_join", None).await;
    Ok(Json(json!({ "job_id": id })))
}

pub async fn galera_leave(State(st): State<AppState>, u: AuthUser, ClientIp(ip): ClientIp, Json(req): Json<ConfirmReq>) -> ApiResult<Json<Value>> {
    if req.confirm != "leave" {
        return Err(ApiError::bad_request("Type 'leave' to confirm"));
    }
    let st2 = st.clone();
    let id = st
        .jobs
        .spawn(cluster::galera::JOB_KIND, "Leave Galera cluster", true, move |ctx| cluster::galera::leave(st2, ctx))
        .await
        .map_err(|e| ApiError::conflict(e.to_string()))?;
    audit(&st.db, Some(u.id), Some(&ip.to_string()), "cluster.galera_leave", None).await;
    Ok(Json(json!({ "job_id": id })))
}

pub async fn galera_recover(State(st): State<AppState>, u: AuthUser, ClientIp(ip): ClientIp, Json(req): Json<ConfirmReq>) -> ApiResult<Json<Value>> {
    if req.confirm != "bootstrap" {
        return Err(ApiError::bad_request("Type 'bootstrap' to confirm"));
    }
    let st2 = st.clone();
    let id = st
        .jobs
        .spawn(cluster::galera::JOB_KIND, "Restart cluster from this node", true, move |ctx| cluster::galera::force_bootstrap(st2, ctx))
        .await
        .map_err(|e| ApiError::conflict(e.to_string()))?;
    audit(&st.db, Some(u.id), Some(&ip.to_string()), "cluster.galera_recover", None).await;
    Ok(Json(json!({ "job_id": id })))
}
