//! Import and migration endpoints.

use super::ClientIp;
use crate::auth::AuthUser;
use crate::db::audit;
use crate::error::{ApiError, ApiResult};
use crate::import::{self, file, remote};
use crate::state::AppState;
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};

fn bad(e: anyhow::Error) -> ApiError {
    ApiError::bad_request(format!("{e:#}"))
}

pub async fn overview(State(st): State<AppState>, _u: AuthUser) -> ApiResult<Json<Value>> {
    let uploads = file::list_uploads(&st).await?;
    type Row = (String, String, String, String, Option<String>, i64, Option<i64>, Option<String>);
    let rows: Vec<Row> = sqlx::query_as("SELECT id, kind, title, status, error, created_at, finished_at, job_id FROM imports ORDER BY created_at DESC LIMIT 40").fetch_all(&st.db).await?;
    let running = st.jobs.running_of_kind(import::JOB_KIND).await?;
    Ok(Json(json!({
        "uploads": uploads,
        "imports": rows.into_iter().map(|(id, kind, title, status, error, created_at, finished_at, job_id)| json!({ "id": id, "kind": kind, "title": title, "status": status, "error": error, "created_at": created_at, "finished_at": finished_at, "job_id": job_id })).collect::<Vec<_>>(),
        "running_job": running,
        "max_file_bytes": file::MAX_FILE_BYTES,
        "chunk_bytes": 8 * 1024 * 1024,
        "this_server_ip": crate::cluster::guess_address(),
    })))
}

pub async fn detail(State(st): State<AppState>, _u: AuthUser, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    type Row = (String, String, String, String, Option<String>, Option<String>, Option<String>, i64, Option<i64>, Option<String>, Option<String>);
    let r: Option<Row> = sqlx::query_as("SELECT id, kind, title, status, options, result, error, created_at, finished_at, job_id, upload_id FROM imports WHERE id = ?").bind(&id).fetch_optional(&st.db).await?;
    let (id, kind, title, status, options, result, error, created_at, finished_at, job_id, upload_id) = r.ok_or_else(|| ApiError::not_found("Import not found"))?;
    let parse = |s: Option<String>| s.and_then(|s| serde_json::from_str::<Value>(&s).ok()).unwrap_or(Value::Null);
    Ok(Json(json!({ "id": id, "kind": kind, "title": title, "status": status, "options": parse(options), "result": parse(result), "error": error, "created_at": created_at, "finished_at": finished_at, "job_id": job_id, "upload_id": upload_id })))
}

#[derive(Deserialize)]
pub struct CreateUpload {
    filename: String,
    size: i64,
}

pub async fn create_upload(State(st): State<AppState>, u: AuthUser, ClientIp(ip): ClientIp, Json(req): Json<CreateUpload>) -> ApiResult<Json<Value>> {
    let up = file::create_upload(&st, u.id, &req.filename, req.size).await.map_err(bad)?;
    audit(&st.db, Some(u.id), Some(&ip.to_string()), "import.upload_start", Some(&up.filename)).await;
    Ok(Json(serde_json::to_value(up).unwrap_or_default()))
}

pub async fn inbox(State(st): State<AppState>, _u: AuthUser) -> ApiResult<Json<Value>> {
    Ok(Json(json!({ "dir": file::inbox_dir(&st).to_string_lossy(), "files": file::list_inbox(&st).map_err(bad)? })))
}

#[derive(Deserialize)]
pub struct UseInbox {
    name: String,
}

pub async fn use_inbox(State(st): State<AppState>, u: AuthUser, ClientIp(ip): ClientIp, Json(req): Json<UseInbox>) -> ApiResult<Json<Value>> {
    let up = file::use_inbox(&st, u.id, &req.name).await.map_err(bad)?;
    audit(&st.db, Some(u.id), Some(&ip.to_string()), "import.inbox_use", Some(&up.filename)).await;
    Ok(Json(serde_json::to_value(up).unwrap_or_default()))
}

pub async fn get_upload(State(st): State<AppState>, _u: AuthUser, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    Ok(Json(serde_json::to_value(file::get_upload(&st, &id).await.map_err(|e| ApiError::not_found(e.to_string()))?).unwrap_or_default()))
}

#[derive(Deserialize)]
pub struct ChunkQ {
    offset: i64,
}

pub async fn chunk(State(st): State<AppState>, _u: AuthUser, Path(id): Path<String>, Query(q): Query<ChunkQ>, body: Bytes) -> ApiResult<Json<Value>> {
    match file::append_chunk(&st, &id, q.offset, body.to_vec()).await {
        Ok(up) => Ok(Json(serde_json::to_value(up).unwrap_or_default())),
        Err(e) => {
            let m = format!("{e:#}");
            if m.starts_with("offset_mismatch:") {
                return Err(ApiError::conflict(m));
            }
            Err(ApiError::bad_request(m))
        }
    }
}

pub async fn delete_upload(State(st): State<AppState>, u: AuthUser, ClientIp(ip): ClientIp, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    file::delete_upload(&st, &id).await.map_err(|e| ApiError::not_found(e.to_string()))?;
    audit(&st.db, Some(u.id), Some(&ip.to_string()), "import.upload_delete", Some(&id)).await;
    Ok(Json(json!({ "ok": true })))
}

pub async fn scan_upload(State(st): State<AppState>, u: AuthUser, ClientIp(ip): ClientIp, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    let job = file::start_scan(&st, &id).await.map_err(|e| ApiError::conflict(format!("{e:#}")))?;
    audit(&st.db, Some(u.id), Some(&ip.to_string()), "import.scan", Some(&id)).await;
    Ok(Json(json!({ "job_id": job })))
}

pub async fn start_file(State(st): State<AppState>, u: AuthUser, ClientIp(ip): ClientIp, Json(req): Json<file::FileImportReq>) -> ApiResult<Json<Value>> {
    if req.confirm != "import" {
        return Err(ApiError::bad_request("Type 'import' to confirm"));
    }
    let detail = format!("{} -> {}", req.upload_id, if req.mode == "single" { req.target.clone() } else { "own databases".into() });
    let id = file::start_import(&st, u.id, req).await.map_err(|e| ApiError::conflict(format!("{e:#}")))?;
    audit(&st.db, Some(u.id), Some(&ip.to_string()), "import.file_start", Some(&detail)).await;
    let job: Option<String> = sqlx::query_scalar("SELECT job_id FROM imports WHERE id = ?").bind(&id).fetch_one(&st.db).await?;
    Ok(Json(json!({ "import_id": id, "job_id": job })))
}

pub async fn cancel(State(st): State<AppState>, u: AuthUser, ClientIp(ip): ClientIp, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    let job: Option<Option<String>> = sqlx::query_scalar("SELECT job_id FROM imports WHERE id = ? AND status = 'running'").bind(&id).fetch_optional(&st.db).await?;
    let job = job.flatten().ok_or_else(|| ApiError::conflict("This import is not running"))?;
    if !import::cancel(&job) {
        return Err(ApiError::conflict("This import is not running"));
    }
    audit(&st.db, Some(u.id), Some(&ip.to_string()), "import.cancel", Some(&id)).await;
    Ok(Json(json!({ "ok": true })))
}

pub async fn remote_scan(State(st): State<AppState>, u: AuthUser, ClientIp(ip): ClientIp, Json(req): Json<RemoteScanReq>) -> ApiResult<Json<Value>> {
    audit(&st.db, Some(u.id), Some(&ip.to_string()), "import.remote_scan", Some(&format!("{}@{}:{}", req.conn.user, req.conn.host, req.conn.port))).await;
    // The password is used for this request only and is never logged or stored.
    remote::scan(&st, &req.conn).await.map(Json).map_err(bad)
}

#[derive(Deserialize)]
pub struct RemoteScanReq {
    conn: remote::Conn,
}

pub async fn remote_start(State(st): State<AppState>, u: AuthUser, ClientIp(ip): ClientIp, Json(req): Json<remote::RemoteImportReq>) -> ApiResult<Json<Value>> {
    if req.confirm != "import" {
        return Err(ApiError::bad_request("Type 'import' to confirm"));
    }
    let detail = format!("{} database(s) from {}", req.databases.len(), req.conn.host);
    let id = remote::start(&st, u.id, req).await.map_err(|e| ApiError::conflict(format!("{e:#}")))?;
    audit(&st.db, Some(u.id), Some(&ip.to_string()), "import.remote_start", Some(&detail)).await;
    let job: Option<String> = sqlx::query_scalar("SELECT job_id FROM imports WHERE id = ?").bind(&id).fetch_one(&st.db).await?;
    Ok(Json(json!({ "import_id": id, "job_id": job })))
}
