//! Import from an uploaded SQL file: resumable upload, scan, then a background import.

use super::reader::{self, Format};
use super::sanitize::{Config, DefinerPolicy, Report, Sanitizer};
use super::{local_client_args, pipe_to_client, session_header, JOB_KIND, SCAN_JOB_KIND};
use crate::jobs::JobCtx;
use crate::mariadb::sqlutil::{ident, is_system_schema, validate_db_name};
use crate::state::AppState;
use crate::util::now;
use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

pub const MAX_FILE_BYTES: i64 = 100 * 1024 * 1024 * 1024;
pub const MAX_CHUNK_BYTES: usize = 16 * 1024 * 1024;
const KEEP_DAYS: i64 = 7;

pub fn imports_dir(st: &AppState) -> PathBuf {
    st.cfg.data_dir.join("imports")
}

/// Files copied to this folder by hand (scp, rsync, wget) can be imported without uploading them again.
pub fn inbox_dir(st: &AppState) -> PathBuf {
    imports_dir(st).join("inbox")
}

fn is_inbox_path(st: &AppState, path: &str) -> bool {
    std::path::Path::new(path).starts_with(inbox_dir(st))
}

pub fn list_inbox(st: &AppState) -> Result<Vec<Value>> {
    let dir = inbox_dir(st);
    std::fs::create_dir_all(&dir)?;
    crate::config::set_mode(&dir, 0o700);
    let mut out = Vec::new();
    for e in std::fs::read_dir(&dir)?.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        let Ok(md) = std::fs::symlink_metadata(e.path()) else { continue };
        if !md.is_file() || clean_filename(&name).map(|c| c != name).unwrap_or(true) {
            continue;
        }
        let mtime = md.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0);
        out.push(json!({ "name": name, "size": md.len(), "modified": mtime }));
    }
    out.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
    Ok(out)
}

/// Make a file from the inbox folder available as an upload (the file itself is never moved or deleted).
pub async fn use_inbox(st: &AppState, user_id: i64, name: &str) -> Result<UploadInfo> {
    if clean_filename(name).map(|c| c != name).unwrap_or(true) {
        bail!("That is not a valid file name");
    }
    let path = inbox_dir(st).join(name);
    let md = std::fs::symlink_metadata(&path).map_err(|_| anyhow!("The file is not in the inbox folder"))?;
    if !md.is_file() {
        bail!("Only regular files in the inbox folder can be used");
    }
    let p = path.to_string_lossy().to_string();
    let existing: Option<String> = sqlx::query_scalar("SELECT id FROM import_uploads WHERE path = ? AND status != 'deleted'").bind(&p).fetch_optional(&st.db).await?;
    let size = md.len() as i64;
    if let Some(id) = existing {
        sqlx::query("UPDATE import_uploads SET size = ?, received = ?, scan = NULL, updated_at = ? WHERE id = ?").bind(size).bind(size).bind(now()).bind(&id).execute(&st.db).await?;
        return get_upload(st, &id).await;
    }
    let id = uuid::Uuid::new_v4().simple().to_string();
    sqlx::query("INSERT INTO import_uploads(id, user_id, filename, size, received, path, status, created_at, updated_at) VALUES(?,?,?,?,?,?,'ready',?,?)")
        .bind(&id).bind(user_id).bind(name).bind(size).bind(size).bind(&p).bind(now()).bind(now())
        .execute(&st.db).await?;
    get_upload(st, &id).await
}

// ------------------------------------------------------------ uploads

#[derive(Serialize)]
pub struct UploadInfo {
    pub id: String,
    pub filename: String,
    pub size: i64,
    pub received: i64,
    pub status: String,
    pub scan: Option<Value>,
    pub created_at: i64,
}

type UploadRow = (String, String, i64, i64, String, Option<String>, i64);

fn info(r: UploadRow) -> UploadInfo {
    UploadInfo { id: r.0, filename: r.1, size: r.2, received: r.3, status: r.4, scan: r.5.and_then(|s| serde_json::from_str(&s).ok()), created_at: r.6 }
}

fn clean_filename(name: &str) -> Result<String> {
    let base = name.rsplit(['/', '\\']).next().unwrap_or("");
    let clean: String = base.chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') { c } else { '_' }).collect();
    let clean = clean.trim_matches('.').to_string();
    let lower = clean.to_ascii_lowercase();
    if clean.is_empty() || clean.len() > 150 {
        bail!("Give the file a normal name (up to 150 characters)");
    }
    if !(lower.ends_with(".sql") || lower.ends_with(".sql.gz") || lower.ends_with(".sql.zst") || lower.ends_with(".gz") || lower.ends_with(".zst") || lower.ends_with(".txt")) {
        bail!("Upload a .sql file, or a compressed dump ending in .sql.gz or .sql.zst");
    }
    Ok(clean)
}

/// Free bytes on the file system holding `path`.
pub fn free_space(path: &std::path::Path) -> u64 {
    let Ok(disks) = sysinfo::Disks::new_with_refreshed_list() else { return 0 };
    let p = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    disks.iter().filter(|d| p.starts_with(d.mount_point())).max_by_key(|d| d.mount_point().as_os_str().len()).map(|d| d.available_space()).unwrap_or(0)
}

pub async fn create_upload(st: &AppState, user_id: i64, filename: &str, size: i64) -> Result<UploadInfo> {
    let filename = clean_filename(filename)?;
    if size < 1 || size > MAX_FILE_BYTES {
        bail!("The file must be between 1 byte and {} GiB", MAX_FILE_BYTES >> 30);
    }
    // Resume an unfinished upload of the same file.
    let existing: Option<UploadRow> = sqlx::query_as("SELECT id, filename, size, received, status, scan, created_at FROM import_uploads WHERE user_id = ? AND filename = ? AND size = ? AND status = 'uploading' ORDER BY created_at DESC LIMIT 1")
        .bind(user_id)
        .bind(&filename)
        .bind(size)
        .fetch_optional(&st.db)
        .await?;
    if let Some(r) = existing {
        return Ok(info(r));
    }
    let dir = imports_dir(&st.clone());
    std::fs::create_dir_all(&dir)?;
    crate::config::set_mode(&dir, 0o700);
    let need = size as u64 + 512 * 1024 * 1024;
    let free = tokio::task::spawn_blocking({
        let d = dir.clone();
        move || free_space(&d)
    })
    .await?;
    if free < need {
        bail!("Not enough free disk space for this file: {} needed, {} available.", crate::alerts::bytes(need), crate::alerts::bytes(free));
    }
    let id = uuid::Uuid::new_v4().to_string();
    let path = dir.join(format!("{id}.upload"));
    std::fs::File::create(&path)?;
    crate::config::set_mode(&path, 0o600);
    let ts = now();
    sqlx::query("INSERT INTO import_uploads(id, user_id, filename, size, received, path, status, created_at, updated_at) VALUES(?,?,?,?,0,?,'uploading',?,?)")
        .bind(&id)
        .bind(user_id)
        .bind(&filename)
        .bind(size)
        .bind(path.to_string_lossy().to_string())
        .bind(ts)
        .bind(ts)
        .execute(&st.db)
        .await?;
    get_upload(st, &id).await
}

pub async fn get_upload(st: &AppState, id: &str) -> Result<UploadInfo> {
    let r: Option<UploadRow> = sqlx::query_as("SELECT id, filename, size, received, status, scan, created_at FROM import_uploads WHERE id = ? AND status != 'deleted'").bind(id).fetch_optional(&st.db).await?;
    r.map(info).ok_or_else(|| anyhow!("Upload not found"))
}

pub async fn list_uploads(st: &AppState) -> Result<Vec<UploadInfo>> {
    let rows: Vec<UploadRow> = sqlx::query_as("SELECT id, filename, size, received, status, scan, created_at FROM import_uploads WHERE status != 'deleted' ORDER BY created_at DESC LIMIT 50").fetch_all(&st.db).await?;
    Ok(rows.into_iter().map(info).collect())
}

/// Append one chunk at `offset`. Chunks must arrive in order; a wrong offset reports where to resume.
pub async fn append_chunk(st: &AppState, id: &str, offset: i64, data: Vec<u8>) -> Result<UploadInfo> {
    if data.is_empty() || data.len() > MAX_CHUNK_BYTES {
        bail!("A chunk must be between 1 byte and {} MiB", MAX_CHUNK_BYTES >> 20);
    }
    let row: Option<(String, i64, i64, String)> = sqlx::query_as("SELECT path, size, received, status FROM import_uploads WHERE id = ?").bind(id).fetch_optional(&st.db).await?;
    let (path, size, received, status) = row.ok_or_else(|| anyhow!("Upload not found"))?;
    if status != "uploading" {
        bail!("This upload is already complete");
    }
    if offset != received {
        bail!("offset_mismatch:{received}");
    }
    let end = received + data.len() as i64;
    if end > size {
        bail!("More data than the announced file size");
    }
    let p = path.clone();
    tokio::task::spawn_blocking(move || -> Result<()> {
        use std::io::{Seek, SeekFrom, Write};
        let mut f = std::fs::OpenOptions::new().write(true).open(&p)?;
        f.seek(SeekFrom::Start(offset as u64))?;
        f.write_all(&data)?;
        Ok(())
    })
    .await??;
    let new_status = if end == size { "ready" } else { "uploading" };
    sqlx::query("UPDATE import_uploads SET received = ?, status = ?, updated_at = ? WHERE id = ?").bind(end).bind(new_status).bind(now()).bind(id).execute(&st.db).await?;
    get_upload(st, id).await
}

pub async fn delete_upload(st: &AppState, id: &str) -> Result<()> {
    let path: Option<String> = sqlx::query_scalar("SELECT path FROM import_uploads WHERE id = ? AND status != 'deleted'").bind(id).fetch_optional(&st.db).await?;
    let path = path.ok_or_else(|| anyhow!("Upload not found"))?;
    // a file placed in the inbox by hand is only forgotten, never deleted
    if !is_inbox_path(st, &path) {
        let _ = std::fs::remove_file(path);
    }
    sqlx::query("UPDATE import_uploads SET status = 'deleted', updated_at = ? WHERE id = ?").bind(now()).bind(id).execute(&st.db).await?;
    Ok(())
}

/// Remove uploads nobody finished or used for a week (they can be huge).
pub fn spawn_cleanup(st: AppState) {
    tokio::spawn(async move {
        loop {
            let cutoff = now() - KEEP_DAYS * 86400;
            let old: Vec<String> = sqlx::query_scalar("SELECT id FROM import_uploads WHERE status != 'deleted' AND updated_at < ? AND path NOT LIKE '%/inbox/%'").bind(cutoff).fetch_all(&st.db).await.unwrap_or_default();
            for id in old {
                let _ = delete_upload(&st, &id).await;
            }
            tokio::time::sleep(Duration::from_secs(6 * 3600)).await;
        }
    });
}

// ------------------------------------------------------------ scan

#[derive(Serialize, Default)]
struct Flavor {
    tool: String,
    server_version: Option<String>,
}

fn detect_flavor(head: &str) -> Flavor {
    let re = |p: &str| regex::Regex::new(p).ok();
    let mut f = Flavor { tool: "unknown".into(), server_version: None };
    if head.contains("-- MariaDB dump") {
        f.tool = "mariadb-dump".into();
    } else if head.contains("-- MySQL dump") {
        f.tool = "mysqldump".into();
    } else if head.contains("phpMyAdmin SQL Dump") {
        f.tool = "phpMyAdmin".into();
    } else if head.contains("Navicat") {
        f.tool = "Navicat".into();
    } else if head.contains("Adminer") {
        f.tool = "Adminer".into();
    }
    f.server_version = re(r"(?m)^--\s*Server version\s+(\S+)").and_then(|r| r.captures(head).map(|c| c[1].to_string()));
    f
}

pub async fn start_scan(st: &AppState, id: &str) -> Result<String> {
    let up = get_upload(st, id).await?;
    if up.status != "ready" {
        bail!("The upload is not finished yet");
    }
    let (st2, id2) = (st.clone(), id.to_string());
    st.jobs.spawn(SCAN_JOB_KIND, &format!("Scan {}", up.filename), true, move |ctx| scan_body(st2, ctx, id2)).await
}

async fn scan_body(st: AppState, ctx: JobCtx, id: String) -> Result<()> {
    let path: String = sqlx::query_scalar("SELECT path FROM import_uploads WHERE id = ?").bind(&id).fetch_one(&st.db).await?;
    let size = std::fs::metadata(&path)?.len().max(1);
    ctx.step(2, "Reading the file").await;
    let (rd, format, count) = reader::open(std::path::Path::new(&path))?;
    let c2 = count.clone();
    let handle = tokio::task::spawn_blocking(move || -> Result<(Report, Flavor, u64, Format)> {
        let mut rd = rd;
        let mut san = Sanitizer::new(Config::scan());
        let mut buf = vec![0u8; 1 << 20];
        let mut sink = Vec::with_capacity(2 << 20);
        let mut total = 0u64;
        let mut flavor = Flavor::default();
        let mut first = true;
        loop {
            let n = rd.read(&mut buf)?;
            if n == 0 {
                break;
            }
            if first {
                first = false;
                reader::check_looks_like_sql(&buf[..n.min(65536)])?;
                flavor = detect_flavor(&String::from_utf8_lossy(&buf[..n.min(16384)]));
            }
            total += n as u64;
            sink.clear();
            let _ = san.feed(&buf[..n], &mut sink);
        }
        sink.clear();
        let _ = san.finish(&mut sink);
        Ok((san.report().clone(), flavor, total, format))
    });
    tokio::pin!(handle);
    let (report, flavor, uncompressed, format) = loop {
        tokio::select! {
            r = &mut handle => break r??,
            _ = tokio::time::sleep(Duration::from_secs(1)) => {
                let pct = 2 + (c2.load(Ordering::Relaxed) * 96 / size) as i64;
                ctx.progress(pct, Some("Scanning the file")).await;
            }
        }
    };
    let scan = json!({
        "format": format,
        "size": size,
        "uncompressed": uncompressed,
        "statements": report.statements,
        "tool": flavor.tool,
        "server_version": flavor.server_version,
        "databases": report.databases,
        "dropped": report.dropped,
        "version_comments_removed": report.version_comments_removed,
        "collations": report.collations,
        "definers": report.definers,
        "warnings": report.warnings,
        "violations": report.violations,
        "scanned_at": now(),
    });
    sqlx::query("UPDATE import_uploads SET scan = ?, updated_at = ? WHERE id = ?").bind(scan.to_string()).bind(now()).bind(&id).execute(&st.db).await?;
    ctx.log(&format!("{} statements, {} databases named in the file, {} problem(s) found", report.statements, report.databases.len(), report.violations.len())).await;
    for v in &report.violations {
        ctx.log_stream("err", &format!("NOT ALLOWED: {v}")).await;
    }
    Ok(())
}

// ------------------------------------------------------------ import

#[derive(Debug, Clone, Deserialize)]
pub struct DbMap {
    pub source: String,
    pub target: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct FileImportReq {
    pub upload_id: String,
    /// "single": everything goes into `target`. "multi": the file's own databases, named as in `databases`.
    pub mode: String,
    #[serde(default)]
    pub target: String,
    #[serde(default)]
    pub create_target: bool,
    #[serde(default)]
    pub allow_existing: bool,
    #[serde(default)]
    pub charset: Option<String>,
    #[serde(default)]
    pub collation: Option<String>,
    #[serde(default)]
    pub databases: Vec<DbMap>,
    /// multi mode, a target database already exists: "fail" or "replace"
    #[serde(default)]
    pub if_exists: String,
    #[serde(default = "yes")]
    pub fix_collations: bool,
    /// "auto" (keep a definer that exists here, replace others), "strip" or "keep"
    #[serde(default = "auto")]
    pub definer: String,
    #[serde(default)]
    pub definer_fallback: Option<String>,
    #[serde(default = "yes")]
    pub drop_account_statements: bool,
    #[serde(default)]
    pub continue_on_error: bool,
    #[serde(default = "yes")]
    pub lenient_mode: bool,
    #[serde(default = "yes")]
    pub write_binlog: bool,
    /// Group many INSERTs into one transaction (much faster, especially on Galera).
    #[serde(default = "yes")]
    pub batch_commit: bool,
    pub confirm: String,
}

fn yes() -> bool {
    true
}
fn auto() -> String {
    "auto".into()
}

pub async fn insert_import(st: &AppState, kind: &str, user_id: i64, title: &str, options: &Value, upload_id: Option<&str>) -> Result<String> {
    let id = uuid::Uuid::new_v4().to_string();
    sqlx::query("INSERT INTO imports(id, kind, user_id, title, status, options, upload_id, created_at) VALUES(?,?,?,?,'running',?,?,?)")
        .bind(&id)
        .bind(kind)
        .bind(user_id)
        .bind(title)
        .bind(options.to_string())
        .bind(upload_id)
        .bind(now())
        .execute(&st.db)
        .await?;
    Ok(id)
}

pub async fn finish_import(st: &AppState, id: &str, status: &str, result: Option<&Value>, error: Option<&str>, job_id: Option<&str>) {
    let _ = sqlx::query("UPDATE imports SET status = ?, result = ?, error = ?, job_id = COALESCE(?, job_id), finished_at = ? WHERE id = ?")
        .bind(status)
        .bind(result.map(|r| r.to_string()))
        .bind(error)
        .bind(job_id)
        .bind(now())
        .bind(id)
        .execute(&st.db)
        .await;
}

/// Checks that must hold before anything is started.
pub async fn precheck(st: &AppState) -> Result<()> {
    if st.mariadb.server_binary().is_none() {
        bail!("Install MariaDB first");
    }
    if crate::cluster::role(st).await == "replica" {
        bail!("This server is a read-only replica. Import on the primary; the data will reach this server by replication.");
    }
    st.mariadb.pool().await.context("MariaDB is not running")?;
    Ok(())
}

pub async fn start_import(st: &AppState, user_id: i64, req: FileImportReq) -> Result<String> {
    precheck(st).await?;
    let up = get_upload(st, &req.upload_id).await?;
    if up.status != "ready" {
        bail!("The upload is not finished yet");
    }
    let scan = up.scan.clone().ok_or_else(|| anyhow!("Scan the file first"))?;
    if let Some(v) = scan["violations"].as_array().and_then(|a| a.first()) {
        bail!("This file cannot be imported: {}", v.as_str().unwrap_or(""));
    }
    let free = tokio::task::spawn_blocking({
        let d = st.cfg.data_dir.clone();
        move || free_space(&d)
    })
    .await?;
    let uncompressed = scan["uncompressed"].as_u64().unwrap_or(0);
    // Data, indexes and the binary log together are a good deal larger than the text.
    if free < uncompressed + uncompressed / 2 {
        bail!("Not enough free disk space: loading {} of SQL needs about {} free, {} is available.", crate::alerts::bytes(uncompressed), crate::alerts::bytes(uncompressed + uncompressed / 2), crate::alerts::bytes(free));
    }
    let opts = serde_json::to_value(json!({
        "mode": req.mode, "target": req.target, "databases": req.databases.iter().map(|d| json!({"source": d.source, "target": d.target})).collect::<Vec<_>>(),
        "if_exists": req.if_exists, "fix_collations": req.fix_collations, "definer": req.definer, "continue_on_error": req.continue_on_error,
        "lenient_mode": req.lenient_mode, "write_binlog": req.write_binlog, "file": up.filename,
    }))?;
    let title = if req.mode == "single" { format!("Import {} into {}", up.filename, req.target) } else { format!("Import {}", up.filename) };
    let import_id = insert_import(st, "file", user_id, &title, &opts, Some(&req.upload_id)).await?;
    let (st2, iid) = (st.clone(), import_id.clone());
    let spawned = st
        .jobs
        .spawn(JOB_KIND, &title, true, move |ctx| async move {
            let job_id = ctx.id.clone();
            let flag = super::register_cancel(&job_id);
            let r = run_import(&st2, &ctx, &req, &scan, flag).await;
            super::unregister_cancel(&job_id);
            match &r {
                Ok(result) => finish_import(&st2, &iid, "success", Some(result), None, Some(&job_id)).await,
                Err(e) => {
                    let msg = format!("{e:#}");
                    let status = if msg.starts_with("Cancelled") { "cancelled" } else { "failed" };
                    finish_import(&st2, &iid, status, None, Some(&msg), Some(&job_id)).await
                }
            }
            r.map(|_| ())
        })
        .await;
    match spawned {
        Ok(job_id) => {
            let _ = sqlx::query("UPDATE imports SET job_id = ? WHERE id = ?").bind(&job_id).bind(&import_id).execute(&st.db).await;
            Ok(import_id)
        }
        Err(e) => {
            finish_import(st, &import_id, "failed", None, Some(&e.to_string()), None).await;
            Err(e)
        }
    }
}

/// Existing local accounts as (user, host).
pub async fn local_accounts(st: &AppState) -> HashSet<(String, String)> {
    let Ok(pool) = st.mariadb.pool().await else { return HashSet::new() };
    sqlx::query_as::<_, (String, String)>("SELECT User, Host FROM mysql.user").fetch_all(&pool).await.map(|r| r.into_iter().collect()).unwrap_or_default()
}

/// Which account objects (views, routines, triggers) should belong to when their original owner is unknown here.
pub async fn definer_fallback(st: &AppState, spec: Option<&str>, target_dbs: &[String]) -> (String, String, bool) {
    if let Some((u, h)) = spec.and_then(|s| s.rsplit_once('@')) {
        return (u.trim_matches('`').to_string(), h.trim_matches('`').to_string(), true);
    }
    if let Ok(pool) = st.mariadb.pool().await {
        for db in target_dbs {
            let r: Option<(String, String)> = sqlx::query_as("SELECT User, Host FROM mysql.db WHERE Db = ? AND User NOT LIKE 'mdbpanel\\_%' AND User != '' ORDER BY User LIMIT 1").bind(db).fetch_optional(&pool).await.ok().flatten();
            if let Some((u, h)) = r {
                return (u, h, true);
            }
        }
    }
    (crate::mariadb::ADMIN_USER.to_string(), "localhost".to_string(), false)
}

pub fn definer_policy(mode: &str, known: HashSet<(String, String)>, fallback: (String, String)) -> DefinerPolicy {
    match mode {
        "keep" => DefinerPolicy::Keep,
        "strip" => DefinerPolicy::Strip,
        _ => DefinerPolicy::KeepKnown { known, fallback },
    }
}

fn valid_target(name: &str) -> Result<()> {
    validate_db_name(name)?;
    if is_system_schema(name) || name.starts_with("mdbpanel_") {
        bail!("'{name}' is reserved and can't be a target");
    }
    Ok(())
}

pub async fn db_exists(pool: &sqlx::MySqlPool, name: &str) -> Result<(bool, i64)> {
    let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM information_schema.SCHEMATA WHERE SCHEMA_NAME = ?").bind(name).fetch_one(pool).await?;
    let t: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM information_schema.TABLES WHERE TABLE_SCHEMA = ?").bind(name).fetch_one(pool).await?;
    Ok((n > 0, t))
}

/// Tables, rows (estimated) and size of the given databases, for the report.
/// Retried a few times on a fresh connection: after a very long load the old connections may have gone.
pub async fn summarise(st: &AppState, dbs: &[String]) -> Value {
    let mut out = Vec::new();
    for d in dbs {
        let mut last_err = String::new();
        let mut entry = None;
        for attempt in 0..4 {
            if attempt > 0 {
                tokio::time::sleep(Duration::from_secs(2)).await;
                st.mariadb.reset_pool().await;
            }
            match summarise_one(st, d).await {
                Ok(v) => {
                    entry = Some(v);
                    break;
                }
                Err(e) => last_err = format!("{e:#}"),
            }
        }
        out.push(entry.unwrap_or_else(|| json!({ "database": d, "error": format!("Could not count what arrived: {last_err}") })));
    }
    Value::Array(out)
}

async fn summarise_one(st: &AppState, d: &str) -> Result<Value> {
    let pool = st.mariadb.pool().await?;
    let (tables, rows, bytes): (i64, i64, i64) = sqlx::query_as("SELECT COUNT(*), CAST(COALESCE(SUM(TABLE_ROWS),0) AS SIGNED), CAST(COALESCE(SUM(DATA_LENGTH+INDEX_LENGTH),0) AS SIGNED) FROM information_schema.TABLES WHERE TABLE_SCHEMA = ? AND TABLE_TYPE = 'BASE TABLE'").bind(d).fetch_one(&pool).await?;
    let views: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM information_schema.VIEWS WHERE TABLE_SCHEMA = ?").bind(d).fetch_one(&pool).await?;
    let routines: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM information_schema.ROUTINES WHERE ROUTINE_SCHEMA = ?").bind(d).fetch_one(&pool).await?;
    let triggers: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM information_schema.TRIGGERS WHERE TRIGGER_SCHEMA = ?").bind(d).fetch_one(&pool).await?;
    Ok(json!({ "database": d, "tables": tables, "rows": rows, "bytes": bytes, "views": views, "routines": routines, "triggers": triggers }))
}

async fn run_import(st: &AppState, ctx: &JobCtx, req: &FileImportReq, scan: &Value, cancel: Arc<std::sync::atomic::AtomicBool>) -> Result<Value> {
    let pool = st.mariadb.pool().await?;
    let path: String = sqlx::query_scalar("SELECT path FROM import_uploads WHERE id = ?").bind(&req.upload_id).fetch_one(&st.db).await?;
    let file_dbs: Vec<String> = scan["databases"].as_array().map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect()).unwrap_or_default();

    // ---- targets
    ctx.step(3, "Preparing the target database(s)").await;
    let single = req.mode == "single";
    let mut cfg = Config { fix_collations: req.fix_collations, strip_new_version_comments: true, definer: DefinerPolicy::Keep, single_target: single, rename: HashMap::new(), allowed_dbs: HashSet::new(), drop_account_statements: req.drop_account_statements, collect_violations: false, commit_every_bytes: super::commit_every(req.batch_commit) };
    let mut targets: Vec<String> = Vec::new();
    if single {
        valid_target(&req.target)?;
        if file_dbs.len() > 1 {
            bail!("This file contains {} databases ({}). Use \"keep the file's databases\" instead of a single target.", file_dbs.len(), file_dbs.join(", "));
        }
        let (exists, tables) = db_exists(&pool, &req.target).await?;
        if !exists {
            if !req.create_target {
                bail!("Database '{}' does not exist. Tick \"create it\" or pick an existing database.", req.target);
            }
            let cs = req.charset.clone().unwrap_or_else(|| "utf8mb4".into());
            let co = req.collation.clone().unwrap_or_else(|| "utf8mb4_unicode_ci".into());
            sqlx::raw_sql(sqlx::AssertSqlSafe(format!("CREATE DATABASE {} CHARACTER SET {} COLLATE {}", ident(&req.target), cs_ok(&cs)?, cs_ok(&co)?))).execute(&pool).await.context("creating the target database")?;
            ctx.log(&format!("Created database {}", req.target)).await;
        } else if tables > 0 && !req.allow_existing {
            bail!("Database '{}' already has {tables} table(s). Importing may replace tables with the same names; tick \"allow overwriting\" to continue.", req.target);
        }
        if let Some(src) = file_dbs.first() {
            cfg.rename.insert(src.clone(), req.target.clone());
        }
        targets.push(req.target.clone());
    } else {
        if req.databases.is_empty() {
            bail!("Choose at least one database to import");
        }
        for m in &req.databases {
            if !file_dbs.contains(&m.source) {
                bail!("The file does not contain a database named '{}'", m.source);
            }
            valid_target(&m.target)?;
            let (exists, _) = db_exists(&pool, &m.target).await?;
            if exists {
                if req.if_exists != "replace" {
                    bail!("Database '{}' already exists. Choose another name or allow replacing it.", m.target);
                }
                ctx.log(&format!("Replacing existing database {}", m.target)).await;
                sqlx::raw_sql(sqlx::AssertSqlSafe(format!("DROP DATABASE {}", ident(&m.target)))).execute(&pool).await?;
            }
            sqlx::raw_sql(sqlx::AssertSqlSafe(format!("CREATE DATABASE {} CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci", ident(&m.target)))).execute(&pool).await?;
            cfg.allowed_dbs.insert(m.source.clone());
            cfg.rename.insert(m.source.clone(), m.target.clone());
            targets.push(m.target.clone());
        }
    }

    // ---- definers
    let known = local_accounts(st).await;
    let (fu, fh, found) = definer_fallback(st, req.definer_fallback.as_deref(), &targets).await;
    if req.definer == "auto" && !found {
        ctx.log("No account has privileges on the target database, so views and routines whose owner is missing here will belong to the panel's own administrator account.").await;
    }
    let cfg_fallback = (fu.clone(), fh.clone());
    cfg.definer = definer_policy(&req.definer, known, (fu, fh));

    // ---- load
    ctx.step(8, "Loading the data").await;
    let size = std::fs::metadata(&path)?.len().max(1);
    let (rd, _format, count) = reader::open(std::path::Path::new(&path))?;
    let args = local_client_args(if single { Some(&req.target) } else { None }, req.continue_on_error);
    let header = session_header(req.lenient_mode, req.write_binlog, req.batch_commit);
    // `count` is the compressed bytes read from disk (progress); the pipe counts the SQL text separately.
    let (text_bytes, cancel2) = (Arc::new(std::sync::atomic::AtomicU64::new(0)), cancel.clone());
    let handle = tokio::task::spawn_blocking(move || pipe_to_client(rd, cfg, &header, &args, cancel2, text_bytes));
    tokio::pin!(handle);
    let started = std::time::Instant::now();
    let mut last_pct = 0;
    let res = loop {
        tokio::select! {
            r = &mut handle => break r??,
            _ = tokio::time::sleep(Duration::from_secs(2)) => {
                let read = count.load(Ordering::Relaxed);
                let pct = 8 + (read * 88 / size) as i64;
                ctx.progress(pct, Some("Loading the data")).await;
                if pct / 10 != last_pct / 10 {
                    last_pct = pct;
                    ctx.log(&format!("{}% of the file read ({} in {}s)", (read * 100 / size).min(100), crate::alerts::bytes(read), started.elapsed().as_secs())).await;
                }
            }
        }
    };
    let elapsed = started.elapsed().as_secs();

    for l in res.errors.iter().take(40) {
        ctx.log_stream("err", l).await;
    }
    if res.cancelled {
        bail!("Cancelled. Whatever was loaded so far stays in the database; drop it if you do not want it.");
    }
    if let Some(v) = &res.violation {
        bail!("The file was stopped because it contains something not allowed: {v}. Data loaded before that point stays in the database.");
    }
    let error_lines: Vec<&String> = res.errors.iter().filter(|l| l.starts_with("ERROR")).collect();
    if !res.client_ok && !req.continue_on_error {
        bail!("{}. Data loaded before the error stays in the database; fix the file or the target and import again.", super::first_error(&res.errors).unwrap_or_else(|| "The import failed".into()));
    }

    ctx.step(97, "Counting what arrived").await;
    let summary = summarise(st, &targets).await;
    Ok(json!({
        "kind": "file",
        "elapsed_secs": elapsed,
        "bytes_read": res.bytes_in,
        "statements": res.report.statements,
        "databases": summary,
        "fixes": {
            "collations": res.report.collations,
            "version_comments_removed": res.report.version_comments_removed,
            "definers_rewritten": res.report.definers_rewritten,
            "dropped": res.report.dropped,
        },
        "warnings": res.report.warnings,
        "definer_fallback": definer_note(&req.definer, found, &cfg_fallback, res.report.definers_rewritten),
        "error_count": error_lines.len(),
        "errors": error_lines.iter().take(50).collect::<Vec<_>>(),
    }))
}

/// Tell the user when views/routines now belong to the panel's all-powerful account.
pub fn definer_note(mode: &str, found_account: bool, fallback: &(String, String), rewritten: u64) -> Value {
    if mode == "auto" && !found_account && rewritten > 0 {
        json!({
            "account": format!("{}@{}", fallback.0, fallback.1),
            "objects": rewritten,
            "message": "Some views, routines or triggers belonged to accounts that do not exist on this server, so they now run as the panel's administrator account, which has full rights. Create the application's database user and re-create those objects under it, or re-import choosing an account for them.",
        })
    } else {
        Value::Null
    }
}

fn cs_ok(s: &str) -> Result<&str> {
    if !s.is_empty() && s.len() <= 40 && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        Ok(s)
    } else {
        bail!("'{s}' is not a valid character set or collation name")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filenames_are_cleaned() {
        assert_eq!(clean_filename("../../etc/my dump.sql").unwrap(), "my_dump.sql");
        assert_eq!(clean_filename("C:\\x\\db.SQL.GZ").unwrap(), "db.SQL.GZ");
        assert!(clean_filename("evil.php").is_err());
        assert!(clean_filename("").is_err());
        assert!(clean_filename(&format!("{}.sql", "a".repeat(200))).is_err());
    }

    #[test]
    fn flavour_detection() {
        let f = detect_flavor("-- MySQL dump 10.13  Distrib 8.0.36, for Linux (x86_64)\n--\n-- Host: localhost    Database: shop\n-- Server version\t8.0.36\n");
        assert_eq!((f.tool.as_str(), f.server_version.as_deref()), ("mysqldump", Some("8.0.36")));
        assert_eq!(detect_flavor("-- phpMyAdmin SQL Dump\n").tool, "phpMyAdmin");
        assert_eq!(detect_flavor("SELECT 1;").tool, "unknown");
    }

    #[test]
    fn charset_names_are_checked() {
        assert!(cs_ok("utf8mb4_unicode_ci").is_ok());
        assert!(cs_ok("x'; DROP DATABASE y; --").is_err());
        assert!(cs_ok("").is_err());
    }
}
