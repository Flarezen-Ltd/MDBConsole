//! Live server introspection: process list, global status, InnoDB status.

use super::{MariaDb, ADMIN_USER};
use anyhow::Result;
use serde::Serialize;
use sqlx::Row;

#[derive(Debug, Serialize)]
pub struct Process {
    pub id: u64,
    pub user: String,
    pub host: String,
    pub db: Option<String>,
    pub command: String,
    pub time: i64,
    pub time_ms: f64,
    pub state: Option<String>,
    pub info: Option<String>,
    pub memory_used: i64,
    pub examined_rows: i64,
    /// Background/system thread or the panel's own connection.
    pub internal: bool,
}

pub async fn processlist(mdb: &MariaDb) -> Result<Vec<Process>> {
    let pool = mdb.pool().await?;
    let rows = sqlx::query(
        "SELECT ID, USER, HOST, DB, COMMAND, TIME, TIME_MS + 0e0 AS TIME_MS, STATE, LEFT(INFO, 4000) AS INFO,
                MEMORY_USED, EXAMINED_ROWS
         FROM information_schema.PROCESSLIST ORDER BY TIME_MS DESC",
    )
    .fetch_all(&pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|r| {
            let user: String = r.try_get("USER").unwrap_or_default();
            let command: String = r.try_get("COMMAND").unwrap_or_default();
            let info: Option<String> = r.try_get("INFO").ok().flatten();
            let internal = user == "system user"
                || command == "Daemon"
                || (user == ADMIN_USER && info.as_deref().is_some_and(|q| q.contains("PROCESSLIST") || q.contains("GLOBAL STATUS")));
            Process {
                id: int(&r, "ID").max(0) as u64,
                host: r.try_get("HOST").unwrap_or_default(),
                db: r.try_get("DB").ok().flatten(),
                time: int(&r, "TIME"),
                time_ms: r.try_get::<f64, _>("TIME_MS").unwrap_or(0.0),
                state: r.try_get("STATE").ok().flatten(),
                memory_used: int(&r, "MEMORY_USED"),
                examined_rows: int(&r, "EXAMINED_ROWS"),
                user,
                command,
                info,
                internal,
            }
        })
        .collect())
}

/// Read an integer column regardless of its exact SQL width/signedness.
fn int(r: &sqlx::mysql::MySqlRow, col: &str) -> i64 {
    r.try_get::<i64, _>(col)
        .or_else(|_| r.try_get::<u64, _>(col).map(|v| v as i64))
        .or_else(|_| r.try_get::<i32, _>(col).map(i64::from))
        .or_else(|_| r.try_get::<u32, _>(col).map(i64::from))
        .unwrap_or(0)
}

pub async fn kill(mdb: &MariaDb, id: u64, connection: bool) -> Result<()> {
    let pool = mdb.pool().await?;
    // `id` is a u64, so formatting it into the statement is injection-safe.
    let sql = if connection { format!("KILL CONNECTION {id}") } else { format!("KILL QUERY {id}") };
    sqlx::raw_sql(sqlx::AssertSqlSafe(sql)).execute(&pool).await?;
    Ok(())
}

#[derive(Debug, Serialize)]
pub struct StatusVar {
    pub name: String,
    pub value: String,
}

pub async fn global_status(mdb: &MariaDb) -> Result<Vec<StatusVar>> {
    let pool = mdb.pool().await?;
    let rows = sqlx::query("SHOW GLOBAL STATUS").fetch_all(&pool).await?;
    Ok(rows
        .into_iter()
        .filter_map(|r| Some(StatusVar { name: r.try_get(0).ok()?, value: r.try_get(1).ok()? }))
        .collect())
}

pub async fn innodb_status(mdb: &MariaDb) -> Result<String> {
    let pool = mdb.pool().await?;
    let row = sqlx::query("SHOW ENGINE INNODB STATUS").fetch_one(&pool).await?;
    Ok(row.try_get::<String, _>("Status").unwrap_or_default())
}
