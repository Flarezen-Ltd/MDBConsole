//! Databases, tables, character sets and table maintenance.

use super::sqlutil::{ident, is_system_schema, literal, validate_db_name, validate_table_name};
use super::MariaDb;
use crate::jobs::JobCtx;
use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use sqlx::mysql::MySqlRow;
use sqlx::Row;

fn s(r: &MySqlRow, c: &str) -> Option<String> {
    r.try_get::<Option<String>, _>(c).ok().flatten()
}
fn n(r: &MySqlRow, c: &str) -> i64 {
    r.try_get::<i64, _>(c)
        .or_else(|_| r.try_get::<u64, _>(c).map(|v| v as i64))
        .or_else(|_| r.try_get::<Option<i64>, _>(c).map(|v| v.unwrap_or(0)))
        .or_else(|_| r.try_get::<Option<u64>, _>(c).map(|v| v.unwrap_or(0) as i64))
        .unwrap_or(0)
}

#[derive(Debug, Serialize)]
pub struct Database {
    pub name: String,
    pub charset: String,
    pub collation: String,
    pub tables: i64,
    pub views: i64,
    pub rows: i64,
    pub data_bytes: i64,
    pub index_bytes: i64,
    pub free_bytes: i64,
    pub system: bool,
}

pub async fn list(mdb: &MariaDb) -> Result<Vec<Database>> {
    let pool = mdb.pool().await?;
    let rows = sqlx::query(
        "SELECT s.SCHEMA_NAME AS name, s.DEFAULT_CHARACTER_SET_NAME AS charset, s.DEFAULT_COLLATION_NAME AS collation,
                CAST(COALESCE(SUM(t.TABLE_TYPE = 'BASE TABLE'), 0) AS SIGNED) AS tables,
                CAST(COALESCE(SUM(t.TABLE_TYPE = 'VIEW'), 0) AS SIGNED) AS views,
                CAST(COALESCE(SUM(t.TABLE_ROWS), 0) AS SIGNED) AS rows_,
                CAST(COALESCE(SUM(t.DATA_LENGTH), 0) AS SIGNED) AS data_bytes,
                CAST(COALESCE(SUM(t.INDEX_LENGTH), 0) AS SIGNED) AS index_bytes,
                CAST(COALESCE(SUM(t.DATA_FREE), 0) AS SIGNED) AS free_bytes
         FROM information_schema.SCHEMATA s
         LEFT JOIN information_schema.TABLES t ON t.TABLE_SCHEMA = s.SCHEMA_NAME
         GROUP BY s.SCHEMA_NAME, s.DEFAULT_CHARACTER_SET_NAME, s.DEFAULT_COLLATION_NAME
         ORDER BY s.SCHEMA_NAME",
    )
    .fetch_all(&pool)
    .await?;
    Ok(rows
        .iter()
        .map(|r| {
            let name = s(r, "name").unwrap_or_default();
            Database {
                system: is_system_schema(&name),
                charset: s(r, "charset").unwrap_or_default(),
                collation: s(r, "collation").unwrap_or_default(),
                tables: n(r, "tables"),
                views: n(r, "views"),
                rows: n(r, "rows_"),
                data_bytes: n(r, "data_bytes"),
                index_bytes: n(r, "index_bytes"),
                free_bytes: n(r, "free_bytes"),
                name,
            }
        })
        .collect())
}

#[derive(Debug, Serialize)]
pub struct Collation {
    pub name: String,
    pub charset: String,
    pub is_default: bool,
}

#[derive(Debug, Serialize)]
pub struct Charsets {
    pub charsets: Vec<String>,
    pub collations: Vec<Collation>,
    pub server_charset: String,
    pub server_collation: String,
    pub engines: Vec<String>,
}

pub async fn charsets(mdb: &MariaDb) -> Result<Charsets> {
    let pool = mdb.pool().await?;
    let cols = sqlx::query(
        "SELECT COLLATION_NAME, CHARACTER_SET_NAME, IS_DEFAULT FROM information_schema.COLLATIONS
         WHERE CHARACTER_SET_NAME IS NOT NULL ORDER BY CHARACTER_SET_NAME, COLLATION_NAME",
    )
    .fetch_all(&pool)
    .await?;
    let collations: Vec<Collation> = cols
        .iter()
        .map(|r| Collation {
            name: s(r, "COLLATION_NAME").unwrap_or_default(),
            charset: s(r, "CHARACTER_SET_NAME").unwrap_or_default(),
            is_default: s(r, "IS_DEFAULT").as_deref() == Some("Yes"),
        })
        .collect();
    let mut charsets: Vec<String> = collations.iter().map(|c| c.charset.clone()).collect();
    charsets.dedup();
    let row = sqlx::query("SELECT @@character_set_server, @@collation_server").fetch_one(&pool).await?;
    let engines: Vec<String> = sqlx::query("SELECT ENGINE FROM information_schema.ENGINES WHERE SUPPORT IN ('YES','DEFAULT') AND ENGINE NOT IN ('PERFORMANCE_SCHEMA','MRG_MyISAM','CSV','SEQUENCE') ORDER BY ENGINE")
        .fetch_all(&pool)
        .await?
        .iter()
        .filter_map(|r| s(r, "ENGINE"))
        .collect();
    Ok(Charsets {
        charsets,
        collations,
        server_charset: row.try_get(0).unwrap_or_default(),
        server_collation: row.try_get(1).unwrap_or_default(),
        engines,
    })
}

async fn validate_collation(mdb: &MariaDb, charset: &str, collation: &str) -> Result<()> {
    let cs = charsets(mdb).await?;
    if !cs.collations.iter().any(|c| c.name == collation && c.charset == charset) {
        bail!("Collation '{collation}' does not belong to character set '{charset}'");
    }
    Ok(())
}

#[derive(Debug, Deserialize)]
pub struct CreateDb {
    pub name: String,
    pub charset: String,
    pub collation: String,
}

pub async fn create(mdb: &MariaDb, req: &CreateDb) -> Result<()> {
    validate_db_name(&req.name)?;
    validate_collation(mdb, &req.charset, &req.collation).await?;
    let pool = mdb.pool().await?;
    let exists: Option<String> = sqlx::query_scalar("SELECT SCHEMA_NAME FROM information_schema.SCHEMATA WHERE SCHEMA_NAME = ?")
        .bind(&req.name)
        .fetch_optional(&pool)
        .await?;
    if exists.is_some() {
        bail!("Database '{}' already exists", req.name);
    }
    let sql = format!(
        "CREATE DATABASE {} CHARACTER SET {} COLLATE {}",
        ident(&req.name),
        literal(&req.charset),
        literal(&req.collation)
    );
    sqlx::raw_sql(sqlx::AssertSqlSafe(sql)).execute(&pool).await?;
    Ok(())
}

pub async fn alter(mdb: &MariaDb, name: &str, charset: &str, collation: &str) -> Result<()> {
    validate_db_name(name)?;
    validate_collation(mdb, charset, collation).await?;
    let pool = mdb.pool().await?;
    let sql = format!("ALTER DATABASE {} CHARACTER SET {} COLLATE {}", ident(name), literal(charset), literal(collation));
    sqlx::raw_sql(sqlx::AssertSqlSafe(sql)).execute(&pool).await?;
    Ok(())
}

pub async fn drop(mdb: &MariaDb, name: &str) -> Result<()> {
    validate_db_name(name)?;
    let pool = mdb.pool().await?;
    sqlx::raw_sql(sqlx::AssertSqlSafe(format!("DROP DATABASE {}", ident(name)))).execute(&pool).await?;
    Ok(())
}

#[derive(Debug, Serialize)]
pub struct Table {
    pub name: String,
    pub kind: String,
    pub engine: Option<String>,
    pub rows: i64,
    pub data_bytes: i64,
    pub index_bytes: i64,
    pub free_bytes: i64,
    pub collation: Option<String>,
    pub row_format: Option<String>,
    pub auto_increment: Option<i64>,
    pub has_primary_key: bool,
    pub created: Option<String>,
    pub updated: Option<String>,
    pub comment: Option<String>,
}

pub async fn tables(mdb: &MariaDb, db: &str) -> Result<Vec<Table>> {
    let pool = mdb.pool().await?;
    let rows = sqlx::query(
        "SELECT t.TABLE_NAME AS name, t.TABLE_TYPE AS kind, t.ENGINE AS engine,
                CAST(COALESCE(t.TABLE_ROWS, 0) AS SIGNED) AS rows_,
                CAST(COALESCE(t.DATA_LENGTH, 0) AS SIGNED) AS data_bytes,
                CAST(COALESCE(t.INDEX_LENGTH, 0) AS SIGNED) AS index_bytes,
                CAST(COALESCE(t.DATA_FREE, 0) AS SIGNED) AS free_bytes,
                t.TABLE_COLLATION AS collation, t.ROW_FORMAT AS row_format,
                CAST(t.AUTO_INCREMENT AS SIGNED) AS auto_increment,
                CAST(t.CREATE_TIME AS CHAR) AS created, CAST(t.UPDATE_TIME AS CHAR) AS updated, t.TABLE_COMMENT AS comment,
                EXISTS(SELECT 1 FROM information_schema.TABLE_CONSTRAINTS c
                       WHERE c.TABLE_SCHEMA = t.TABLE_SCHEMA AND c.TABLE_NAME = t.TABLE_NAME AND c.CONSTRAINT_TYPE = 'PRIMARY KEY') AS has_pk
         FROM information_schema.TABLES t WHERE t.TABLE_SCHEMA = ? ORDER BY t.TABLE_NAME",
    )
    .bind(db)
    .fetch_all(&pool)
    .await?;
    Ok(rows
        .iter()
        .map(|r| Table {
            name: s(r, "name").unwrap_or_default(),
            kind: if s(r, "kind").as_deref() == Some("VIEW") { "view".into() } else { "table".into() },
            engine: s(r, "engine"),
            rows: n(r, "rows_"),
            data_bytes: n(r, "data_bytes"),
            index_bytes: n(r, "index_bytes"),
            free_bytes: n(r, "free_bytes"),
            collation: s(r, "collation"),
            row_format: s(r, "row_format"),
            auto_increment: r.try_get::<Option<i64>, _>("auto_increment").ok().flatten(),
            has_primary_key: n(r, "has_pk") == 1,
            created: s(r, "created"),
            updated: s(r, "updated"),
            comment: s(r, "comment").filter(|c| !c.is_empty()),
        })
        .collect())
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum TableAction {
    Optimize,
    Analyze,
    Check,
    Repair,
    ConvertEngine,
    ConvertCharset,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TableActionReq {
    pub tables: Vec<String>,
    pub action: TableAction,
    pub engine: Option<String>,
    pub charset: Option<String>,
    pub collation: Option<String>,
}

pub async fn validate_action(mdb: &MariaDb, db: &str, req: &TableActionReq) -> Result<()> {
    if is_system_schema(db) {
        bail!("System databases can't be modified");
    }
    if req.tables.is_empty() || req.tables.len() > 1000 {
        bail!("Select between 1 and 1000 tables");
    }
    for t in &req.tables {
        validate_table_name(t)?;
    }
    match req.action {
        TableAction::ConvertEngine => {
            let engine = req.engine.as_deref().unwrap_or_default();
            if !charsets(mdb).await?.engines.iter().any(|e| e.eq_ignore_ascii_case(engine)) {
                bail!("Unsupported storage engine '{engine}'");
            }
        }
        TableAction::ConvertCharset => {
            validate_collation(mdb, req.charset.as_deref().unwrap_or_default(), req.collation.as_deref().unwrap_or_default()).await?;
        }
        _ => {}
    }
    Ok(())
}

/// Job body: run the maintenance statement table by table and log the results.
pub async fn run_action(ctx: JobCtx, mdb: MariaDb, db: String, req: TableActionReq) -> Result<()> {
    let pool = mdb.pool().await?;
    let total = req.tables.len();
    let mut failures = 0;
    for (i, t) in req.tables.iter().enumerate() {
        let target = format!("{}.{}", ident(&db), ident(t));
        let sql = match req.action {
            TableAction::Optimize => format!("OPTIMIZE TABLE {target}"),
            TableAction::Analyze => format!("ANALYZE TABLE {target}"),
            TableAction::Check => format!("CHECK TABLE {target}"),
            TableAction::Repair => format!("REPAIR TABLE {target}"),
            TableAction::ConvertEngine => format!("ALTER TABLE {target} ENGINE = {}", ident(req.engine.as_deref().unwrap_or("InnoDB"))),
            TableAction::ConvertCharset => format!(
                "ALTER TABLE {target} CONVERT TO CHARACTER SET {} COLLATE {}",
                literal(req.charset.as_deref().unwrap_or_default()),
                literal(req.collation.as_deref().unwrap_or_default())
            ),
        };
        ctx.progress((i * 100 / total) as i64, Some(&format!("{t} ({}/{total})", i + 1))).await;
        ctx.log(&format!("$ {sql}")).await;
        let started = std::time::Instant::now();
        match sqlx::query(sqlx::AssertSqlSafe(sql)).fetch_all(&pool).await {
            Ok(rows) => {
                // OPTIMIZE/ANALYZE/CHECK/REPAIR return (Table, Op, Msg_type, Msg_text) rows.
                for r in rows {
                    let ty = r.try_get::<String, _>("Msg_type").unwrap_or_default();
                    let text = r.try_get::<String, _>("Msg_text").unwrap_or_default();
                    let stream = if ty == "error" { "err" } else { "out" };
                    if ty == "error" {
                        failures += 1;
                    }
                    ctx.log_stream(stream, &format!("  {ty}: {text}")).await;
                }
                ctx.log(&format!("  done in {:.1}s", started.elapsed().as_secs_f64())).await;
            }
            Err(e) => {
                failures += 1;
                let msg = match &e {
                    sqlx::Error::Database(d) => d.message().to_string(),
                    other => other.to_string(),
                };
                ctx.log_stream("err", &format!("  error: {msg}")).await;
            }
        }
    }
    if failures > 0 {
        bail!("{failures} of {total} table(s) reported errors");
    }
    ctx.log(&format!("Finished {total} table(s)")).await;
    Ok(())
}
