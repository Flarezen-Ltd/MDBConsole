use super::ClientIp;
use crate::auth::AuthUser;
use crate::db::audit;
use crate::error::{ApiError, ApiResult};
use crate::mariadb::{files, tuning, variables};
use crate::state::AppState;
use axum::extract::{Path, Query, State};
use axum::Json;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Serialize)]
pub struct VariablesResp {
    variables: Vec<variables::VarInfo>,
    pending_restart: Vec<String>,
}

pub async fn list_variables(State(st): State<AppState>, _u: AuthUser) -> ApiResult<Json<VariablesResp>> {
    let variables = variables::list(&st.db, &st.mariadb).await?;
    let pending_restart = variables.iter().filter(|v| v.pending.is_some()).map(|v| v.name.clone()).collect();
    Ok(Json(VariablesResp { variables, pending_restart }))
}

#[derive(Deserialize)]
pub struct ApplyReq {
    changes: Vec<variables::Change>,
    /// Also save dynamic changes to the config file (default true).
    #[serde(default = "yes")]
    persist: bool,
}
fn yes() -> bool {
    true
}

pub async fn apply_variables(
    State(st): State<AppState>,
    u: AuthUser,
    ClientIp(ip): ClientIp,
    Json(req): Json<ApplyReq>,
) -> ApiResult<Json<Vec<variables::ChangeResult>>> {
    let results = variables::apply(&st.db, &st.mariadb, Some(u.id), &req.changes, req.persist)
        .await
        .map_err(|e| ApiError::bad_request(format!("{e:#}")))?;
    let summary: Vec<String> = req
        .changes
        .iter()
        .zip(&results)
        .map(|(c, r)| format!("{}={} ({})", c.name, c.value, if r.ok { "ok" } else { "failed" }))
        .collect();
    audit(&st.db, Some(u.id), Some(&ip.to_string()), "config.variables", Some(&summary.join(", "))).await;
    Ok(Json(results))
}

pub async fn recommendations(State(st): State<AppState>, _u: AuthUser) -> ApiResult<Json<Vec<tuning::Recommendation>>> {
    Ok(Json(tuning::recommendations(&st.mariadb).await?))
}

pub async fn list_files(State(st): State<AppState>, _u: AuthUser) -> ApiResult<Json<Vec<files::ConfFile>>> {
    Ok(Json(files::list(&st.mariadb)))
}

#[derive(Deserialize)]
pub struct FileQ {
    path: String,
}

pub async fn read_file(State(st): State<AppState>, _u: AuthUser, Query(q): Query<FileQ>) -> ApiResult<Json<Value>> {
    let p = files::resolve_allowed(&st.mariadb, &q.path).map_err(|e| ApiError::bad_request(e.to_string()))?;
    let content = files::read(&p)?;
    Ok(Json(json!({ "path": q.path, "content": content })))
}

#[derive(Deserialize)]
pub struct SaveFileReq {
    path: String,
    content: String,
    #[serde(default)]
    restart: bool,
}

pub async fn save_file(
    State(st): State<AppState>,
    u: AuthUser,
    ClientIp(ip): ClientIp,
    Json(req): Json<SaveFileReq>,
) -> ApiResult<Json<Value>> {
    let p = files::resolve_allowed(&st.mariadb, &req.path).map_err(|e| ApiError::bad_request(e.to_string()))?;
    let result = files::save_and_maybe_restart(&st.db, &st.mariadb, Some(u.id), &p, &req.content, "Edited in config editor", req.restart).await;
    audit(
        &st.db,
        Some(u.id),
        Some(&ip.to_string()),
        "config.file_save",
        Some(&format!("{}{}{}", req.path, if req.restart { " +restart" } else { "" }, if result.is_err() { " (rejected)" } else { "" })),
    )
    .await;
    result.map_err(|e| ApiError::bad_request(format!("{e:#}")))?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
pub struct HistoryQ {
    limit: Option<i64>,
}

pub async fn history(State(st): State<AppState>, _u: AuthUser, Query(q): Query<HistoryQ>) -> ApiResult<Json<Vec<files::HistoryEntry>>> {
    Ok(Json(files::history(&st.db, q.limit.unwrap_or(100)).await?))
}

pub async fn history_entry(State(st): State<AppState>, _u: AuthUser, Path(id): Path<i64>) -> ApiResult<Json<files::HistoryEntry>> {
    files::history_entry(&st.db, id).await?.map(Json).ok_or_else(|| ApiError::not_found("History entry not found"))
}

#[derive(Deserialize)]
pub struct RevertReq {
    #[serde(default)]
    restart: bool,
    /// "undo" (default): reverse only this change on top of the current file.
    /// "file": restore the whole file as it was before this change.
    #[serde(default)]
    mode: Option<String>,
}

/// Undo a change (reverse patch) or restore the whole file version.
pub async fn revert(
    State(st): State<AppState>,
    u: AuthUser,
    ClientIp(ip): ClientIp,
    Path(id): Path<i64>,
    Json(req): Json<RevertReq>,
) -> ApiResult<Json<Value>> {
    let entry = files::history_entry(&st.db, id).await?.ok_or_else(|| ApiError::not_found("History entry not found"))?;
    let p = files::resolve_allowed(&st.mariadb, &entry.path).map_err(|e| ApiError::bad_request(e.to_string()))?;
    let before = entry.content_before.unwrap_or_default();
    let after = entry.content_after.unwrap_or_default();
    let whole_file = req.mode.as_deref() == Some("file");
    let (content, note) = if whole_file {
        (before, format!("Restored file to before change #{id}"))
    } else {
        let current = files::read(&p)?;
        let undone = files::reverse_apply(&before, &after, &current).map_err(|e| ApiError::conflict(e.to_string()))?;
        (undone, format!("Undid change #{id}"))
    };
    files::save_and_maybe_restart(&st.db, &st.mariadb, Some(u.id), &p, &content, &note, req.restart)
        .await
        .map_err(|e| ApiError::bad_request(format!("{e:#}")))?;
    audit(&st.db, Some(u.id), Some(&ip.to_string()), "config.revert", Some(&format!("#{id} {}", entry.path))).await;
    Ok(Json(json!({ "ok": true })))
}
