use super::ClientIp;
use crate::auth::AuthUser;
use crate::backup::{destinations, schedules, Kind};
use crate::db::audit;
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use axum::extract::{Path, Query, State};
use axum::Json;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

fn bad(e: anyhow::Error) -> ApiError {
    ApiError::bad_request(format!("{e:#}"))
}

// ------------------------------------------------------------ recovery key

pub async fn key_status(State(st): State<AppState>, _u: AuthUser) -> ApiResult<Json<crate::backup::KeyStatus>> {
    Ok(Json(st.backups.key_status().await?))
}

pub async fn key_generate(State(st): State<AppState>, u: AuthUser, ClientIp(ip): ClientIp) -> ApiResult<Json<Value>> {
    let secret = st.backups.generate_key().await.map_err(bad)?;
    audit(&st.db, Some(u.id), Some(&ip.to_string()), "backup.key_generate", None).await;
    Ok(Json(json!({ "secret": secret })))
}

#[derive(Deserialize)]
pub struct ImportReq {
    secret: String,
}

pub async fn key_import(State(st): State<AppState>, u: AuthUser, ClientIp(ip): ClientIp, Json(req): Json<ImportReq>) -> ApiResult<Json<Value>> {
    st.backups.import_key(&req.secret).await.map_err(bad)?;
    audit(&st.db, Some(u.id), Some(&ip.to_string()), "backup.key_import", None).await;
    Ok(Json(json!({ "ok": true })))
}

// ------------------------------------------------------------ destinations

pub async fn dest_list(State(st): State<AppState>, _u: AuthUser) -> ApiResult<Json<Vec<destinations::Destination>>> {
    Ok(Json(destinations::list(&st.db).await?))
}

pub async fn dest_create(State(st): State<AppState>, u: AuthUser, ClientIp(ip): ClientIp, Json(req): Json<destinations::DestinationInput>) -> ApiResult<Json<Value>> {
    let id = destinations::create(&st.db, &st.backups.secrets, &req).await.map_err(bad)?;
    audit(&st.db, Some(u.id), Some(&ip.to_string()), "backup.destination_create", Some(&format!("{} ({}/{})", req.name, req.endpoint, req.bucket))).await;
    Ok(Json(json!({ "id": id })))
}

pub async fn dest_update(
    State(st): State<AppState>,
    u: AuthUser,
    ClientIp(ip): ClientIp,
    Path(id): Path<i64>,
    Json(req): Json<destinations::DestinationInput>,
) -> ApiResult<Json<Value>> {
    destinations::update(&st.db, &st.backups.secrets, id, &req).await.map_err(bad)?;
    audit(&st.db, Some(u.id), Some(&ip.to_string()), "backup.destination_update", Some(&req.name)).await;
    Ok(Json(json!({ "ok": true })))
}

pub async fn dest_delete(State(st): State<AppState>, u: AuthUser, ClientIp(ip): ClientIp, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    let d = destinations::get(&st.db, id).await.map_err(bad)?;
    destinations::delete(&st.db, id).await?;
    audit(&st.db, Some(u.id), Some(&ip.to_string()), "backup.destination_delete", Some(&d.name)).await;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
pub struct TestReq {
    /// Test an existing destination (uses its stored secret when none given).
    id: Option<i64>,
    #[serde(flatten)]
    input: destinations::DestinationInput,
}

pub async fn dest_test(State(st): State<AppState>, _u: AuthUser, Json(req): Json<TestReq>) -> ApiResult<Json<Value>> {
    let existing = match req.id {
        Some(id) => Some(st.backups.secrets.decrypt(&destinations::get(&st.db, id).await.map_err(bad)?.secret_enc)?),
        None => None,
    };
    let (s3, prefix) = destinations::client_from_input(&req.input, existing).map_err(bad)?;
    let started = std::time::Instant::now();
    s3.test(&prefix).await.map_err(bad)?;
    Ok(Json(json!({ "ok": true, "ms": started.elapsed().as_millis() })))
}

// ------------------------------------------------------------ schedules & runs

pub async fn sched_list(State(st): State<AppState>, _u: AuthUser) -> ApiResult<Json<Vec<schedules::ScheduleView>>> {
    Ok(Json(schedules::list(&st.db).await?))
}

pub async fn sched_create(State(st): State<AppState>, u: AuthUser, ClientIp(ip): ClientIp, Json(req): Json<schedules::ScheduleInput>) -> ApiResult<Json<Value>> {
    let id = schedules::create(&st.db, &req).await.map_err(bad)?;
    audit(&st.db, Some(u.id), Some(&ip.to_string()), "backup.schedule_create", Some(&format!("{} {} '{}'", req.name, req.kind, req.cron))).await;
    Ok(Json(json!({ "id": id })))
}

pub async fn sched_update(
    State(st): State<AppState>,
    u: AuthUser,
    ClientIp(ip): ClientIp,
    Path(id): Path<i64>,
    Json(req): Json<schedules::ScheduleInput>,
) -> ApiResult<Json<Value>> {
    schedules::update(&st.db, id, &req).await.map_err(bad)?;
    audit(&st.db, Some(u.id), Some(&ip.to_string()), "backup.schedule_update", Some(&req.name)).await;
    Ok(Json(json!({ "ok": true })))
}

pub async fn sched_delete(State(st): State<AppState>, u: AuthUser, ClientIp(ip): ClientIp, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    schedules::delete(&st.db, id).await?;
    audit(&st.db, Some(u.id), Some(&ip.to_string()), "backup.schedule_delete", Some(&id.to_string())).await;
    Ok(Json(json!({ "ok": true })))
}

pub async fn sched_run(State(st): State<AppState>, u: AuthUser, ClientIp(ip): ClientIp, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    st.backups.key_status().await?.configured.then_some(()).ok_or_else(|| ApiError::bad_request("Set up the recovery key first"))?;
    let s = schedules::get(&st.db, id).await.map_err(bad)?;
    let job = schedules::launch(&st.backups, &s).await.map_err(|e| ApiError::conflict(format!("{e:#}")))?;
    audit(&st.db, Some(u.id), Some(&ip.to_string()), "backup.run_now", Some(&s.name)).await;
    Ok(Json(json!({ "job_id": job })))
}

#[derive(Deserialize)]
pub struct RunReq {
    destination_id: i64,
    kind: String,
    #[serde(default)]
    databases: Option<Vec<String>>,
}

/// One-off backup without a schedule.
pub async fn run_once(State(st): State<AppState>, u: AuthUser, ClientIp(ip): ClientIp, Json(req): Json<RunReq>) -> ApiResult<Json<Value>> {
    let kind = Kind::parse(&req.kind).map_err(bad)?;
    st.backups.key_status().await?.configured.then_some(()).ok_or_else(|| ApiError::bad_request("Set up the recovery key first"))?;
    destinations::get(&st.db, req.destination_id).await.map_err(bad)?;
    let b = st.backups.clone();
    let (dest, dbs) = (req.destination_id, req.databases.clone());
    let title = format!("Manual {} backup", kind.as_str());
    let job = st
        .jobs
        .spawn(&format!("backup-manual-{dest}-{}", kind.as_str()), &title, true, move |ctx| async move {
            match kind {
                Kind::Binlog => b.run_binlog(ctx, dest).await,
                _ => b.run_full(ctx, dest, kind, None, dbs).await,
            }
        })
        .await
        .map_err(|e| ApiError::conflict(e.to_string()))?;
    audit(&st.db, Some(u.id), Some(&ip.to_string()), "backup.run_manual", Some(kind.as_str())).await;
    Ok(Json(json!({ "job_id": job })))
}

// ------------------------------------------------------------ history

#[derive(Serialize, sqlx::FromRow)]
pub struct BackupRow {
    id: String,
    schedule_id: Option<i64>,
    destination_id: i64,
    kind: String,
    status: String,
    started_at: i64,
    finished_at: Option<i64>,
    size_bytes: i64,
    object_prefix: String,
    error: Option<String>,
    job_id: Option<String>,
    databases: Option<String>,
}

#[derive(Deserialize)]
pub struct HistQ {
    limit: Option<i64>,
}

pub async fn history(State(st): State<AppState>, _u: AuthUser, Query(q): Query<HistQ>) -> ApiResult<Json<Vec<BackupRow>>> {
    Ok(Json(
        sqlx::query_as(
            "SELECT id, schedule_id, destination_id, kind, status, started_at, finished_at, size_bytes, object_prefix, error, job_id,
                    json_extract(manifest, '$.databases') AS databases
             FROM backups WHERE status != 'deleted' ORDER BY started_at DESC LIMIT ?",
        )
        .bind(q.limit.unwrap_or(100).clamp(1, 1000))
        .fetch_all(&st.db)
        .await?,
    ))
}

pub async fn delete_backup(State(st): State<AppState>, u: AuthUser, ClientIp(ip): ClientIp, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    st.backups.delete_backup(&id).await.map_err(bad)?;
    audit(&st.db, Some(u.id), Some(&ip.to_string()), "backup.delete", Some(&id)).await;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Serialize, sqlx::FromRow)]
pub struct BinlogSummary {
    destination_id: i64,
    files: i64,
    size_bytes: i64,
    first_ts: Option<i64>,
    last_ts: Option<i64>,
    last_upload: Option<i64>,
}

pub async fn binlogs(State(st): State<AppState>, _u: AuthUser) -> ApiResult<Json<Vec<BinlogSummary>>> {
    Ok(Json(
        sqlx::query_as(
            "SELECT destination_id, COUNT(*) AS files, COALESCE(SUM(size_bytes),0) AS size_bytes, MIN(COALESCE(start_ts, end_ts)) AS first_ts,
                    MAX(end_ts) AS last_ts, MAX(uploaded_at) AS last_upload
             FROM binlog_uploads WHERE pruned = 0 GROUP BY destination_id",
        )
        .fetch_all(&st.db)
        .await?,
    ))
}

pub async fn verify(State(st): State<AppState>, u: AuthUser, ClientIp(ip): ClientIp, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    let b = st.backups.clone();
    let bid = id.clone();
    let job = st
        .jobs
        .spawn(&format!("backup-verify-{id}"), &format!("Verify backup {id}"), true, move |ctx| async move { b.verify(ctx, bid).await })
        .await
        .map_err(|e| ApiError::conflict(e.to_string()))?;
    audit(&st.db, Some(u.id), Some(&ip.to_string()), "backup.verify", Some(&id)).await;
    Ok(Json(json!({ "job_id": job })))
}

// ------------------------------------------------------------ restore

#[derive(Deserialize)]
pub struct ScanReq {
    destination_id: i64,
}

pub async fn restore_scan(State(st): State<AppState>, _u: AuthUser, Json(req): Json<ScanReq>) -> ApiResult<Json<Vec<crate::backup::restore::ServerInfo>>> {
    Ok(Json(st.backups.scan(req.destination_id).await.map_err(bad)?))
}

#[derive(Deserialize)]
pub struct CatalogReq {
    destination_id: i64,
    server_id: String,
    /// Recovery key; omit to use the key configured on this panel.
    #[serde(default)]
    key: Option<String>,
}

pub async fn restore_catalog(State(st): State<AppState>, _u: AuthUser, Json(req): Json<CatalogReq>) -> ApiResult<Json<crate::backup::restore::Catalog>> {
    let id = st.backups.resolve_identity(req.key.as_deref()).await.map_err(bad)?;
    Ok(Json(st.backups.catalog(req.destination_id, &req.server_id, &id).await.map_err(bad)?))
}

#[derive(Deserialize)]
pub struct StartRestoreReq {
    #[serde(flatten)]
    restore: crate::backup::restore::RestoreRequest,
    #[serde(default)]
    key: Option<String>,
    /// Must be "restore".
    confirm: String,
}

pub async fn restore_start(State(st): State<AppState>, u: AuthUser, ClientIp(ip): ClientIp, Json(req): Json<StartRestoreReq>) -> ApiResult<Json<Value>> {
    if req.confirm != "restore" {
        return Err(ApiError::bad_request("Type restore to confirm"));
    }
    let identity = st.backups.resolve_identity(req.key.as_deref()).await.map_err(bad)?;
    // Refuse to restore over a running install/uninstall.
    if let Some(j) = st.jobs.running_of_kind(crate::mariadb::JOB_KIND).await? {
        return Err(ApiError::conflict(format!("A MariaDB job is running ({j})")));
    }
    let b = st.backups.clone();
    let r = req.restore.clone();
    let title = format!("Restore backup {}{}", r.backup_id, if r.pitr_target.is_some() { " (point in time)" } else { "" });
    let job = st
        .jobs
        .spawn("restore", &title, true, move |ctx| async move { b.restore(ctx, r, identity).await })
        .await
        .map_err(|e| ApiError::conflict(e.to_string()))?;
    audit(
        &st.db,
        Some(u.id),
        Some(&ip.to_string()),
        "backup.restore_start",
        Some(&format!("{} server {} pitr {:?} dbs {:?}", req.restore.backup_id, req.restore.server_id, req.restore.pitr_target, req.restore.databases)),
    )
    .await;
    Ok(Json(json!({ "job_id": job })))
}
