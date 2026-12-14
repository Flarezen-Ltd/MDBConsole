use crate::auth::AuthUser;
use crate::error::ApiResult;
use crate::metrics::{self, Sample, Series};
use crate::state::AppState;
use axum::extract::{Query, State};
use axum::Json;
use serde::Deserialize;

#[derive(Deserialize)]
pub struct HistoryQ {
    /// Window in seconds (default 1h, max 24h).
    range: Option<i64>,
    /// Only samples newer than this unix ts (incremental live updates).
    since: Option<i64>,
}

pub async fn history(State(st): State<AppState>, _u: AuthUser, Query(q): Query<HistoryQ>) -> ApiResult<Json<Series>> {
    Ok(Json(metrics::history(&st.db, q.range.unwrap_or(3600), q.since).await?))
}

pub async fn latest(State(st): State<AppState>, _u: AuthUser) -> ApiResult<Json<Option<Sample>>> {
    Ok(Json(metrics::latest(&st.db).await?))
}
