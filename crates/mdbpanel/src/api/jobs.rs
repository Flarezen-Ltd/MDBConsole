use crate::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::jobs::{Job, JobEvent, LogLine};
use crate::state::AppState;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap};
use axum::response::Response;
use axum::Json;
use serde::Deserialize;

#[derive(Deserialize)]
pub struct ListQ {
    limit: Option<i64>,
}

pub async fn list(State(st): State<AppState>, _u: AuthUser, Query(q): Query<ListQ>) -> ApiResult<Json<Vec<Job>>> {
    Ok(Json(st.jobs.list(q.limit.unwrap_or(50).clamp(1, 500)).await?))
}

pub async fn get(State(st): State<AppState>, _u: AuthUser, Path(id): Path<String>) -> ApiResult<Json<Job>> {
    st.jobs.get(&id).await?.map(Json).ok_or_else(|| ApiError::not_found("Job not found"))
}

#[derive(Deserialize)]
pub struct LogsQ {
    after: Option<i64>,
}

pub async fn logs(
    State(st): State<AppState>,
    _u: AuthUser,
    Path(id): Path<String>,
    Query(q): Query<LogsQ>,
) -> ApiResult<Json<Vec<LogLine>>> {
    Ok(Json(st.jobs.logs(&id, q.after.unwrap_or(0)).await?))
}

/// Live job stream: first replays stored logs, then forwards live events.
pub async fn ws(
    State(st): State<AppState>,
    _u: AuthUser,
    headers: HeaderMap,
    Path(id): Path<String>,
    upgrade: WebSocketUpgrade,
) -> ApiResult<Response> {
    // In dev mode the UI runs on the Next dev server (different port).
    if !st.cfg.dev {
        check_same_origin(&headers)?;
    }
    if st.jobs.get(&id).await?.is_none() {
        return Err(ApiError::not_found("Job not found"));
    }
    Ok(upgrade.on_upgrade(move |socket| stream_job(st, id, socket)))
}

pub(crate) fn check_same_origin(headers: &HeaderMap) -> ApiResult<()> {
    let host = headers.get(header::HOST).and_then(|v| v.to_str().ok()).unwrap_or("");
    if let Some(origin) = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()) {
        let origin_host = origin.split("://").nth(1).unwrap_or("");
        if origin_host != host {
            return Err(ApiError::forbidden("Cross-origin WebSocket rejected"));
        }
    }
    Ok(())
}

async fn stream_job(st: AppState, id: String, mut socket: WebSocket) {
    // Subscribe before reading history so nothing is lost in between.
    let mut rx = st.jobs.subscribe(&id);
    let mut last_seq = 0;
    if let Ok(history) = st.jobs.logs(&id, 0).await {
        for l in history {
            last_seq = l.seq;
            if send(&mut socket, &JobEvent::Log(l)).await.is_err() {
                return;
            }
        }
    }
    if let Ok(Some(job)) = st.jobs.get(&id).await {
        let _ = send(&mut socket, &JobEvent::Progress { progress: job.progress, step: job.step.clone() }).await;
        if rx.is_none() || job.status != "running" {
            let _ = send(&mut socket, &JobEvent::Status { status: job.status, error: job.error }).await;
            return;
        }
    }
    let Some(rx) = rx.as_mut() else { return };
    loop {
        tokio::select! {
            ev = rx.recv() => match ev {
                Ok(JobEvent::Log(l)) if l.seq <= last_seq => continue,
                Ok(ev) => {
                    if let JobEvent::Log(l) = &ev { last_seq = l.seq; }
                    let done = matches!(ev, JobEvent::Status { .. });
                    if send(&mut socket, &ev).await.is_err() || done { return; }
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                    // Catch up from the database.
                    if let Ok(missed) = st.jobs.logs(&id, last_seq).await {
                        for l in missed {
                            last_seq = l.seq;
                            if send(&mut socket, &JobEvent::Log(l)).await.is_err() { return; }
                        }
                    }
                }
                Err(_) => return,
            },
            msg = socket.recv() => match msg {
                Some(Ok(Message::Close(_))) | None | Some(Err(_)) => return,
                _ => {}
            }
        }
    }
}

async fn send(socket: &mut WebSocket, ev: &JobEvent) -> Result<(), axum::Error> {
    let txt = serde_json::to_string(ev).unwrap_or_default();
    socket.send(Message::Text(txt.into())).await
}
