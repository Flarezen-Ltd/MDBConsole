use super::ClientIp;
use crate::auth::AuthUser;
use crate::db::audit;
use crate::error::{ApiError, ApiResult};
use crate::mariadb::schema;
use crate::state::AppState;
use axum::extract::{Path, State};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};

fn bad(e: anyhow::Error) -> ApiError {
    ApiError::bad_request(format!("{e:#}"))
}

pub async fn list(State(st): State<AppState>, _u: AuthUser) -> ApiResult<Json<Vec<schema::Database>>> {
    Ok(Json(schema::list(&st.mariadb).await?))
}

pub async fn charsets(State(st): State<AppState>, _u: AuthUser) -> ApiResult<Json<schema::Charsets>> {
    Ok(Json(schema::charsets(&st.mariadb).await?))
}

pub async fn create(
    State(st): State<AppState>,
    u: AuthUser,
    ClientIp(ip): ClientIp,
    Json(req): Json<schema::CreateDb>,
) -> ApiResult<Json<Value>> {
    schema::create(&st.mariadb, &req).await.map_err(bad)?;
    audit(&st.db, Some(u.id), Some(&ip.to_string()), "db.create", Some(&format!("{} ({})", req.name, req.collation))).await;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
pub struct AlterReq {
    charset: String,
    collation: String,
    /// Also convert every table (runs as a job).
    #[serde(default)]
    convert_tables: bool,
}

pub async fn alter(
    State(st): State<AppState>,
    u: AuthUser,
    ClientIp(ip): ClientIp,
    Path(name): Path<String>,
    Json(req): Json<AlterReq>,
) -> ApiResult<Json<Value>> {
    schema::alter(&st.mariadb, &name, &req.charset, &req.collation).await.map_err(bad)?;
    audit(&st.db, Some(u.id), Some(&ip.to_string()), "db.alter", Some(&format!("{name} -> {}", req.collation))).await;
    let mut job_id = None;
    if req.convert_tables {
        let tables: Vec<String> = schema::tables(&st.mariadb, &name).await?.into_iter().filter(|t| t.kind == "table").map(|t| t.name).collect();
        if !tables.is_empty() {
            let action = schema::TableActionReq {
                tables,
                action: schema::TableAction::ConvertCharset,
                engine: None,
                charset: Some(req.charset.clone()),
                collation: Some(req.collation.clone()),
            };
            let (mdb, db) = (st.mariadb.clone(), name.clone());
            job_id = Some(
                st.jobs
                    .spawn("db-maintenance", &format!("Convert {name} to {}", req.collation), false, move |ctx| schema::run_action(ctx, mdb, db, action))
                    .await?,
            );
        }
    }
    Ok(Json(json!({ "ok": true, "job_id": job_id })))
}

#[derive(Deserialize)]
pub struct DropReq {
    /// Must equal the database name.
    confirm: String,
}

pub async fn drop(
    State(st): State<AppState>,
    u: AuthUser,
    ClientIp(ip): ClientIp,
    Path(name): Path<String>,
    Json(req): Json<DropReq>,
) -> ApiResult<Json<Value>> {
    if req.confirm != name {
        return Err(ApiError::bad_request("Type the database name to confirm"));
    }
    schema::drop(&st.mariadb, &name).await.map_err(bad)?;
    audit(&st.db, Some(u.id), Some(&ip.to_string()), "db.drop", Some(&name)).await;
    Ok(Json(json!({ "ok": true })))
}

pub async fn tables(State(st): State<AppState>, _u: AuthUser, Path(name): Path<String>) -> ApiResult<Json<Vec<schema::Table>>> {
    Ok(Json(schema::tables(&st.mariadb, &name).await?))
}

pub async fn table_action(
    State(st): State<AppState>,
    u: AuthUser,
    ClientIp(ip): ClientIp,
    Path(name): Path<String>,
    Json(req): Json<schema::TableActionReq>,
) -> ApiResult<Json<Value>> {
    schema::validate_action(&st.mariadb, &name, &req).await.map_err(bad)?;
    let label = match req.action {
        schema::TableAction::Optimize => "Optimize",
        schema::TableAction::Analyze => "Analyze",
        schema::TableAction::Check => "Check",
        schema::TableAction::Repair => "Repair",
        schema::TableAction::ConvertEngine => "Convert engine of",
        schema::TableAction::ConvertCharset => "Convert charset of",
    };
    let title = format!("{label} {} table(s) in {name}", req.tables.len());
    audit(&st.db, Some(u.id), Some(&ip.to_string()), "db.table_action", Some(&title)).await;
    let (mdb, db) = (st.mariadb.clone(), name.clone());
    let id = st.jobs.spawn("db-maintenance", &title, false, move |ctx| schema::run_action(ctx, mdb, db, req)).await?;
    Ok(Json(json!({ "job_id": id })))
}
