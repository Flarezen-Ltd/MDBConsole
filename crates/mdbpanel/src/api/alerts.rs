use super::ClientIp;
use crate::alerts::{self, channels::Config, RuleCfg, RULES};
use crate::auth::AuthUser;
use crate::db::audit;
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use axum::extract::{Path, Query, State};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;

fn bad(e: anyhow::Error) -> ApiError {
    ApiError::bad_request(format!("{e:#}"))
}

pub async fn overview(State(st): State<AppState>, _u: AuthUser) -> ApiResult<Json<Value>> {
    let rules = alerts::load_rules(&st).await;
    let defs: Vec<Value> = RULES
        .iter()
        .map(|d| {
            let c = rules.get(d.id);
            json!({
                "id": d.id, "title": d.title, "description": d.description, "severity": d.severity,
                "enabled": c.map(|c| c.enabled).unwrap_or(true),
                "threshold": c.and_then(|c| c.threshold),
                "threshold_label": d.threshold.map(|t| t.0),
                "threshold_min": d.threshold.map(|t| t.2),
                "threshold_max": d.threshold.map(|t| t.3),
            })
        })
        .collect();
    let channels: Vec<Value> = alerts::channels(&st)
        .await?
        .into_iter()
        .map(|c| json!({ "id": c.id, "name": c.name, "kind": c.config.kind(), "min_severity": c.min_severity, "enabled": c.enabled, "config": c.config.public() }))
        .collect();
    let active: Vec<(String, String, String, String, i64)> = sqlx::query_as("SELECT key, rule, severity, message, since FROM alert_state ORDER BY since DESC").fetch_all(&st.db).await?;
    Ok(Json(json!({
        "rules": defs,
        "channels": channels,
        "active": active.into_iter().map(|(key, rule, severity, message, since)| json!({ "key": key, "rule": rule, "severity": severity, "message": message, "since": since })).collect::<Vec<_>>(),
        "mute_until": alerts::mute_until(&st).await,
        "repeat_hours": alerts::repeat_hours(&st).await,
    })))
}

pub async fn history(State(st): State<AppState>, _u: AuthUser, Query(q): Query<HistQ>) -> ApiResult<Json<Value>> {
    let limit = q.limit.unwrap_or(30).clamp(1, 200);
    let offset = q.offset.unwrap_or(0).max(0);
    let total: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM alert_log").fetch_one(&st.db).await?;
    let rows: Vec<(i64, i64, String, String, String, String, Option<String>)> =
        sqlx::query_as("SELECT id, ts, rule, severity, status, message, delivered FROM alert_log ORDER BY id DESC LIMIT ? OFFSET ?").bind(limit).bind(offset).fetch_all(&st.db).await?;
    Ok(Json(json!({
        "total": total,
        "items": rows.into_iter().map(|(id, ts, rule, severity, status, message, delivered)| json!({
            "id": id, "ts": ts, "rule": rule, "severity": severity, "status": status, "message": message,
            "delivered": delivered.and_then(|d| serde_json::from_str::<Value>(&d).ok()).unwrap_or(json!([])),
        })).collect::<Vec<_>>(),
    })))
}

#[derive(Deserialize)]
pub struct HistQ {
    #[serde(default)]
    limit: Option<i64>,
    #[serde(default)]
    offset: Option<i64>,
}

#[derive(Deserialize)]
pub struct SettingsReq {
    rules: HashMap<String, RuleCfg>,
    #[serde(default)]
    repeat_hours: Option<i64>,
}

pub async fn save_settings(State(st): State<AppState>, u: AuthUser, ClientIp(ip): ClientIp, Json(req): Json<SettingsReq>) -> ApiResult<Json<Value>> {
    alerts::save_rules(&st, &req.rules).await.map_err(bad)?;
    if let Some(h) = req.repeat_hours {
        alerts::set_repeat_hours(&st, h).await.map_err(bad)?;
    }
    audit(&st.db, Some(u.id), Some(&ip.to_string()), "alerts.settings", None).await;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
pub struct MuteReq {
    minutes: i64,
}

pub async fn mute(State(st): State<AppState>, u: AuthUser, ClientIp(ip): ClientIp, Json(req): Json<MuteReq>) -> ApiResult<Json<Value>> {
    let until = alerts::set_mute(&st, req.minutes).await.map_err(bad)?;
    audit(&st.db, Some(u.id), Some(&ip.to_string()), "alerts.mute", Some(&format!("{} min", req.minutes))).await;
    Ok(Json(json!({ "mute_until": until })))
}

#[derive(Deserialize)]
pub struct ChannelReq {
    name: String,
    config: Config,
    #[serde(default = "warning")]
    min_severity: String,
    #[serde(default = "yes")]
    enabled: bool,
}

fn warning() -> String {
    "warning".into()
}
fn yes() -> bool {
    true
}

pub async fn channel_create(State(st): State<AppState>, u: AuthUser, ClientIp(ip): ClientIp, Json(req): Json<ChannelReq>) -> ApiResult<Json<Value>> {
    let id = alerts::save_channel(&st, None, &req.name, req.config, &req.min_severity, req.enabled).await.map_err(bad)?;
    audit(&st.db, Some(u.id), Some(&ip.to_string()), "alerts.channel_create", Some(&req.name)).await;
    Ok(Json(json!({ "id": id })))
}

pub async fn channel_update(State(st): State<AppState>, u: AuthUser, ClientIp(ip): ClientIp, Path(id): Path<i64>, Json(req): Json<ChannelReq>) -> ApiResult<Json<Value>> {
    alerts::save_channel(&st, Some(id), &req.name, req.config, &req.min_severity, req.enabled).await.map_err(bad)?;
    audit(&st.db, Some(u.id), Some(&ip.to_string()), "alerts.channel_update", Some(&req.name)).await;
    Ok(Json(json!({ "ok": true })))
}

pub async fn channel_delete(State(st): State<AppState>, u: AuthUser, ClientIp(ip): ClientIp, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    sqlx::query("DELETE FROM notify_channels WHERE id = ?").bind(id).execute(&st.db).await?;
    audit(&st.db, Some(u.id), Some(&ip.to_string()), "alerts.channel_delete", Some(&id.to_string())).await;
    Ok(Json(json!({ "ok": true })))
}

/// Send a test message with a configuration that has not been saved yet.
pub async fn test_config(State(st): State<AppState>, _u: AuthUser, Json(config): Json<Config>) -> ApiResult<Json<Value>> {
    config.validate().map_err(bad)?;
    alerts::send_test(&st, &config).await.map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

/// Test a saved channel (for example after changing a server's firewall).
pub async fn test_saved(State(st): State<AppState>, _u: AuthUser, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    let c = alerts::channels(&st).await?.into_iter().find(|c| c.id == id).ok_or_else(|| ApiError::not_found("Channel not found"))?;
    alerts::send_test(&st, &c.config).await.map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

/// Edit form: test a changed configuration while keeping stored secrets the user left empty.
pub async fn test_edit(State(st): State<AppState>, _u: AuthUser, Path(id): Path<i64>, Json(mut config): Json<Config>) -> ApiResult<Json<Value>> {
    if let Some(old) = alerts::channels(&st).await?.into_iter().find(|c| c.id == id) {
        config.merge_secrets(&old.config);
    }
    config.validate().map_err(bad)?;
    alerts::send_test(&st, &config).await.map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}
