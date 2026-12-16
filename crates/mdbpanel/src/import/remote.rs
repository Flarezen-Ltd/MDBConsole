//! Import from another MySQL/MariaDB server: connect, scan, copy databases (and optionally
//! accounts) and check the row counts afterwards.
//!
//! Everything goes through the stock command-line tools (`mariadb`, `mariadb-dump`), which speak
//! to MySQL 5.7/8.x and MariaDB, handle TLS and MySQL 8's password plugin. The remote password is
//! handed to them through the environment and never stored.

use super::file::{db_exists, definer_fallback, definer_note, definer_policy, finish_import, insert_import, local_accounts, precheck, summarise};
use super::sanitize::{Config, DefinerPolicy};
use super::{local_client_args, pipe_to_client, session_header, JOB_KIND};
use crate::jobs::JobCtx;
use crate::mariadb::sqlutil::{account, ident, is_protected_user, is_system_schema, literal, validate_db_name, DB_PRIVILEGES};
use crate::state::AppState;
use anyhow::{anyhow, bail, Context, Result};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{BufRead, Read};
use std::path::PathBuf;
use std::process::{Command as StdCommand, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::process::Command;

#[derive(Debug, Clone, Deserialize)]
pub struct Conn {
    pub host: String,
    #[serde(default = "port")]
    pub port: u16,
    pub user: String,
    pub password: String,
    /// "encrypted" (default), "verify" (check the certificate) or "off"
    #[serde(default = "enc")]
    pub tls: String,
    /// PEM text of the CA that signed the server certificate (for "verify")
    #[serde(default)]
    pub ca: Option<String>,
}

fn port() -> u16 {
    3306
}
fn enc() -> String {
    "encrypted".into()
}

impl Conn {
    pub fn validate(&self) -> Result<()> {
        let h = self.host.trim();
        if h.is_empty() || h.len() > 253 || !h.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b':' | b'_')) {
            bail!("Enter the server's host name or IP address");
        }
        if self.port == 0 {
            bail!("Enter a valid port");
        }
        if self.user.trim().is_empty() || self.user.len() > 80 || self.user.contains(char::is_control) {
            bail!("Enter the user name");
        }
        if !["encrypted", "verify", "off"].contains(&self.tls.as_str()) {
            bail!("TLS must be encrypted, verify or off");
        }
        if let Some(ca) = &self.ca {
            if !ca.trim().is_empty() && !ca.contains("BEGIN CERTIFICATE") {
                bail!("The CA certificate must be in PEM format (-----BEGIN CERTIFICATE-----)");
            }
        }
        Ok(())
    }
}

/// A CA file written for the duration of one operation.
struct Temp(Option<PathBuf>);
impl Drop for Temp {
    fn drop(&mut self) {
        if let Some(p) = &self.0 {
            let _ = std::fs::remove_file(p);
        }
    }
}

fn write_ca(st: &AppState, conn: &Conn) -> Result<Temp> {
    match conn.ca.as_deref().map(str::trim).filter(|c| !c.is_empty()) {
        Some(pem) => {
            let dir = st.cfg.data_dir.join("tmp");
            std::fs::create_dir_all(&dir)?;
            let p = dir.join(format!("ca-{}.pem", uuid::Uuid::new_v4()));
            std::fs::write(&p, pem)?;
            crate::config::set_mode(&p, 0o600);
            Ok(Temp(Some(p)))
        }
        None => Ok(Temp(None)),
    }
}

/// Client options shared by `mariadb` and `mariadb-dump`.
fn conn_args(conn: &Conn, ca: &Temp, client: bool) -> Vec<String> {
    let mut a: Vec<String> = vec![format!("--host={}", conn.host.trim()), format!("--port={}", conn.port), format!("--user={}", conn.user), "--protocol=tcp".into()];
    if client {
        // mariadb-dump has no such option
        a.push("--connect-timeout=15".into());
    }
    match conn.tls.as_str() {
        "off" => a.push("--skip-ssl".into()),
        "verify" => {
            a.push("--ssl".into());
            a.push("--ssl-verify-server-cert".into());
            if let Some(p) = &ca.0 {
                a.push(format!("--ssl-ca={}", p.display()));
            }
        }
        _ => {
            a.push("--ssl".into());
            a.push("--skip-ssl-verify-server-cert".into());
        }
    }
    a
}

/// Turn the client's error text into something a person can act on.
fn explain(stderr: &str, st_ip: Option<String>, conn: &Conn) -> String {
    let first = stderr.lines().find(|l| l.contains("ERROR")).unwrap_or(stderr).trim().to_string();
    let hint = if first.contains("2002") || first.contains("2003") || first.contains("2005") {
        format!("Could not reach {}:{}. Check the address and port, and that the server's firewall allows connections from this server{}.", conn.host, conn.port, st_ip.map(|i| format!(" ({i})")).unwrap_or_default())
    } else if first.contains("1045") {
        "The server refused the user name or password.".to_string()
    } else if first.contains("1130") || first.contains("1044") {
        format!("The user '{}' is not allowed to connect from this server{}. Create or change the account for this server's address.", conn.user, st_ip.map(|i| format!(" ({i})")).unwrap_or_default())
    } else if first.contains("2026") || first.to_lowercase().contains("ssl") || first.to_lowercase().contains("tls") {
        "The encrypted connection failed. Try \"Encrypted (don't check the certificate)\", provide the CA certificate, or, only on a trusted private network, turn encryption off.".to_string()
    } else {
        String::new()
    };
    if hint.is_empty() { first } else { format!("{hint}\n({first})") }
}

async fn query(st: &AppState, conn: &Conn, ca: &Temp, sql: &str, secs: u64) -> Result<Vec<Vec<String>>> {
    let mut args = conn_args(conn, ca, true);
    args.extend(["-N".into(), "-B".into(), "-e".into(), sql.to_string()]);
    let out = tokio::time::timeout(
        Duration::from_secs(secs),
        Command::new("mariadb").args(&args).env("MYSQL_PWD", &conn.password).stdin(Stdio::null()).output(),
    )
    .await
    .map_err(|_| anyhow!("The server did not answer in {secs} seconds"))?
    .context("starting the mariadb client")?;
    if !out.status.success() {
        bail!("{}", explain(&String::from_utf8_lossy(&out.stderr), crate::cluster::guess_address(), conn));
    }
    let _ = st;
    Ok(String::from_utf8_lossy(&out.stdout).lines().map(|l| l.split('\t').map(|c| c.to_string()).collect()).collect())
}

fn num(s: &str) -> i64 {
    s.parse().unwrap_or(0)
}

const SYS: &str = "('mysql','information_schema','performance_schema','sys')";

// ------------------------------------------------------------ scan

pub async fn scan(st: &AppState, conn: &Conn) -> Result<Value> {
    conn.validate()?;
    let ca = write_ca(st, conn)?;
    let ver = query(st, conn, &ca, "SELECT VERSION(), @@version_comment, @@lower_case_table_names, @@log_bin, CURRENT_USER(), @@character_set_server, @@collation_server", 30).await?;
    let v = ver.first().cloned().unwrap_or_default();
    let version = v.first().cloned().unwrap_or_default();
    let comment = v.get(1).cloned().unwrap_or_default();
    let flavor = if version.to_lowercase().contains("mariadb") { "MariaDB" } else if comment.to_lowercase().contains("percona") { "Percona Server" } else { "MySQL" };
    let lcase = v.get(2).map(|s| num(s)).unwrap_or(0);

    let mut dbs: BTreeMap<String, Value> = BTreeMap::new();
    for r in query(st, conn, &ca, &format!("SELECT SCHEMA_NAME, DEFAULT_CHARACTER_SET_NAME, DEFAULT_COLLATION_NAME FROM information_schema.SCHEMATA WHERE SCHEMA_NAME NOT IN {SYS} ORDER BY 1"), 30).await? {
        if r.len() >= 3 {
            dbs.insert(r[0].clone(), json!({ "name": r[0], "charset": r[1], "collation": r[2], "tables": 0, "rows": 0, "bytes": 0, "views": 0, "routines": 0, "triggers": 0, "events": 0, "engines": {}, "no_primary_key": 0 }));
        }
    }
    let set = |dbs: &mut BTreeMap<String, Value>, name: &str, key: &str, val: i64| {
        if let Some(d) = dbs.get_mut(name) {
            d[key] = json!(val);
        }
    };
    for r in query(st, conn, &ca, &format!("SELECT TABLE_SCHEMA, COUNT(*), COALESCE(SUM(TABLE_ROWS),0), COALESCE(SUM(DATA_LENGTH+INDEX_LENGTH),0) FROM information_schema.TABLES WHERE TABLE_TYPE='BASE TABLE' AND TABLE_SCHEMA NOT IN {SYS} GROUP BY 1"), 60).await? {
        if r.len() >= 4 {
            set(&mut dbs, &r[0], "tables", num(&r[1]));
            set(&mut dbs, &r[0], "rows", num(&r[2]));
            set(&mut dbs, &r[0], "bytes", num(&r[3]));
        }
    }
    for (table, col, key) in [("VIEWS", "TABLE_SCHEMA", "views"), ("ROUTINES", "ROUTINE_SCHEMA", "routines"), ("TRIGGERS", "TRIGGER_SCHEMA", "triggers"), ("EVENTS", "EVENT_SCHEMA", "events")] {
        // Some of these need extra privileges; missing counts are simply left at 0.
        if let Ok(rows) = query(st, conn, &ca, &format!("SELECT {col}, COUNT(*) FROM information_schema.{table} WHERE {col} NOT IN {SYS} GROUP BY 1"), 30).await {
            for r in rows {
                if r.len() >= 2 {
                    set(&mut dbs, &r[0], key, num(&r[1]));
                }
            }
        }
    }
    let mut findings: Vec<Value> = Vec::new();
    let mut note = |level: &str, text: String| findings.push(json!({ "level": level, "text": text }));
    // engines
    let mut odd: BTreeMap<String, i64> = BTreeMap::new();
    let mut myisam = 0;
    if let Ok(rows) = query(st, conn, &ca, &format!("SELECT TABLE_SCHEMA, COALESCE(ENGINE,'?'), COUNT(*) FROM information_schema.TABLES WHERE TABLE_TYPE='BASE TABLE' AND TABLE_SCHEMA NOT IN {SYS} GROUP BY 1,2"), 60).await {
        for r in rows {
            if r.len() >= 3 {
                if let Some(d) = dbs.get_mut(&r[0]) {
                    d["engines"][&r[1]] = json!(num(&r[2]));
                }
                match r[1].as_str() {
                    "InnoDB" | "Aria" | "MEMORY" | "CSV" => {}
                    "MyISAM" => myisam += num(&r[2]),
                    e => *odd.entry(e.to_string()).or_insert(0) += num(&r[2]),
                }
            }
        }
    }
    if myisam > 0 {
        note("warn", format!("{myisam} MyISAM table(s): they can't be copied from a consistent snapshot (writes to them during the copy may be missed or inconsistent). Copy while the application is quiet."));
    }
    for (e, n) in &odd {
        note("warn", format!("{n} table(s) use the {e} engine, which MariaDB may not support; those tables will be created with the default engine or fail."));
    }
    if let Ok(rows) = query(st, conn, &ca, &format!("SELECT t.TABLE_SCHEMA, COUNT(*) FROM information_schema.TABLES t WHERE t.TABLE_TYPE='BASE TABLE' AND t.TABLE_SCHEMA NOT IN {SYS} AND NOT EXISTS (SELECT 1 FROM information_schema.STATISTICS s WHERE s.TABLE_SCHEMA=t.TABLE_SCHEMA AND s.TABLE_NAME=t.TABLE_NAME AND s.INDEX_NAME='PRIMARY') GROUP BY 1"), 90).await {
        let total: i64 = rows.iter().filter(|r| r.len() >= 2).map(|r| num(&r[1])).sum();
        for r in rows {
            if r.len() >= 2 {
                set(&mut dbs, &r[0], "no_primary_key", num(&r[1]));
            }
        }
        if total > 0 {
            note("info", format!("{total} table(s) have no primary key. Fine on a single server, but they do not work well with Galera clusters or replication."));
        }
    }
    if let Ok(rows) = query(st, conn, &ca, "SELECT DISTINCT COLLATION_NAME FROM information_schema.COLUMNS WHERE COLLATION_NAME LIKE '%\\_0900\\_%' LIMIT 20", 60).await {
        if !rows.is_empty() {
            note("info", format!("MySQL 8 collations in use ({}). They will be mapped to MariaDB equivalents automatically (utf8mb4_unicode_ci / utf8mb4_bin); sorting of accented text may differ slightly.", rows.iter().map(|r| r[0].clone()).collect::<Vec<_>>().join(", ")));
        }
    }
    if lcase != 0 {
        note("warn", format!("The source runs with lower_case_table_names={lcase} (case-insensitive table names, typical of Windows/macOS). This server is case-sensitive: code that mixes upper and lower case in table names can break."));
    }
    if flavor == "MySQL" && version.starts_with("8") {
        note("info", "MySQL 8 source: views, routines and triggers are checked as they are created; anything MariaDB does not understand is reported afterwards.".into());
    }
    // accounts
    let mut users: Vec<Value> = Vec::new();
    let mut users_note = None;
    match query(st, conn, &ca, "SELECT User, Host, plugin FROM mysql.user WHERE User != '' ORDER BY 1, 2", 30).await {
        Ok(rows) => {
            for r in rows {
                if r.len() >= 3 && !is_protected_user(&r[0]) && !matches!(r[0].as_str(), "debian-sys-maint" | "rdsadmin" | "mysql.session" | "mysql.sys" | "mysql.infoschema" | "cloudsqlsuperuser" | "azure_superuser" | "admin") {
                    let native = r[2] == "mysql_native_password" || r[2].is_empty();
                    users.push(json!({ "user": r[0], "host": r[1], "plugin": r[2], "portable": native }));
                }
            }
        }
        Err(_) => users_note = Some("This account cannot read the account list (mysql.user), so users cannot be copied. Databases and data can."),
    }
    let mut priv_ok = true;
    if let Ok(rows) = query(st, conn, &ca, "SHOW GRANTS FOR CURRENT_USER()", 20).await {
        let all = rows.iter().map(|r| r.join(" ")).collect::<Vec<_>>().join("\n").to_uppercase();
        let global_select = all.contains("ON *.*") && (all.contains("ALL PRIVILEGES") || all.contains("SELECT"));
        if !global_select && dbs.is_empty() {
            priv_ok = false;
        }
        if !global_select {
            note("warn", "This account does not have SELECT on every database, so only the databases it can read are listed. Copying routines, events and triggers also needs SHOW VIEW, TRIGGER, EVENT and (for routines) SELECT on mysql.proc or global SELECT.".into());
        }
    }
    if let Some(n) = users_note {
        note("warn", n.into());
    }
    let selected: Vec<&Value> = dbs.values().collect();
    let total_bytes: i64 = selected.iter().map(|d| d["bytes"].as_i64().unwrap_or(0)).sum();
    Ok(json!({
        "server": { "version": version, "flavor": flavor, "comment": comment, "lower_case_table_names": lcase, "binlog": v.get(3).map(|s| s == "1" || s.eq_ignore_ascii_case("ON")).unwrap_or(false), "current_user": v.get(4), "charset": v.get(5), "collation": v.get(6) },
        "databases": dbs.into_values().collect::<Vec<_>>(),
        "users": users,
        "findings": findings,
        "privileges_ok": priv_ok,
        "total_bytes": total_bytes,
        "this_server_ip": crate::cluster::guess_address(),
    }))
}

// ------------------------------------------------------------ migration

#[derive(Debug, Clone, Deserialize)]
pub struct RemoteDb {
    pub source: String,
    pub target: String,
    /// "fail" or "replace"
    #[serde(default)]
    pub if_exists: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct RemoteImportReq {
    pub conn: Conn,
    pub databases: Vec<RemoteDb>,
    /// Copy these accounts ("user@host") too.
    #[serde(default)]
    pub users: Vec<String>,
    #[serde(default = "yes")]
    pub verify: bool,
    #[serde(default = "yes")]
    pub fix_collations: bool,
    #[serde(default = "auto")]
    pub definer: String,
    #[serde(default)]
    pub definer_fallback: Option<String>,
    #[serde(default)]
    pub continue_on_error: bool,
    #[serde(default = "yes")]
    pub lenient_mode: bool,
    #[serde(default = "yes")]
    pub write_binlog: bool,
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

pub async fn start(st: &AppState, user_id: i64, req: RemoteImportReq) -> Result<String> {
    precheck(st).await?;
    req.conn.validate()?;
    if req.databases.is_empty() {
        bail!("Choose at least one database to copy");
    }
    let mut seen = HashSet::new();
    for d in &req.databases {
        validate_db_name(&d.source).map_err(|_| anyhow!("'{}' is not a valid database name", d.source))?;
        validate_db_name(&d.target)?;
        if is_system_schema(&d.target) || d.target.starts_with("mdbpanel_") {
            bail!("'{}' is reserved and can't be a target", d.target);
        }
        if !seen.insert(d.target.clone()) {
            bail!("Two databases would be copied into '{}'", d.target);
        }
    }
    let title = format!("Copy {} database(s) from {}", req.databases.len(), req.conn.host);
    let opts = json!({
        "host": req.conn.host, "port": req.conn.port, "user": req.conn.user, "tls": req.conn.tls,
        "databases": req.databases.iter().map(|d| json!({ "source": d.source, "target": d.target, "if_exists": d.if_exists })).collect::<Vec<_>>(),
        "users": req.users, "verify": req.verify, "definer": req.definer, "continue_on_error": req.continue_on_error,
    });
    let import_id = insert_import(st, "remote", user_id, &title, &opts, None).await?;
    let (st2, iid) = (st.clone(), import_id.clone());
    let spawned = st
        .jobs
        .spawn(JOB_KIND, &title, true, move |ctx| async move {
            let job_id = ctx.id.clone();
            let flag = super::register_cancel(&job_id);
            let r = run(&st2, &ctx, &req, flag).await;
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

struct Dumped {
    ok: bool,
    stderr: Vec<String>,
}

async fn run(st: &AppState, ctx: &JobCtx, req: &RemoteImportReq, cancel: Arc<AtomicBool>) -> Result<Value> {
    let pool = st.mariadb.pool().await?;
    let ca = write_ca(st, &req.conn)?;

    ctx.step(2, "Connecting to the source server").await;
    let scan = scan(st, &req.conn).await?;
    let remote_dbs: HashMap<String, &Value> = scan["databases"].as_array().map(|a| a.iter().filter_map(|d| Some((d["name"].as_str()?.to_string(), d))).collect()).unwrap_or_default();
    let mut est: i64 = 0;
    for d in &req.databases {
        let r = remote_dbs.get(&d.source).ok_or_else(|| anyhow!("The source has no database named '{}' that this account can read", d.source))?;
        est += r["bytes"].as_i64().unwrap_or(0);
    }
    let free = tokio::task::spawn_blocking({
        let p = st.cfg.data_dir.clone();
        move || super::file::free_space(&p)
    })
    .await?;
    if (free as i64) < est + est / 2 {
        bail!("Not enough free disk space: about {} of data is coming, {} is free.", crate::alerts::bytes(est as u64), crate::alerts::bytes(free));
    }
    ctx.log(&format!("{} {} — {} database(s), about {} of data", scan["server"]["flavor"].as_str().unwrap_or(""), scan["server"]["version"].as_str().unwrap_or(""), req.databases.len(), crate::alerts::bytes(est as u64))).await;

    // ---- targets
    ctx.step(4, "Preparing the target databases").await;
    let mut cfg = Config { fix_collations: req.fix_collations, strip_new_version_comments: true, definer: DefinerPolicy::Keep, single_target: false, rename: HashMap::new(), allowed_dbs: HashSet::new(), drop_account_statements: true, collect_violations: false, commit_every_bytes: super::commit_every(req.batch_commit) };
    let mut targets = Vec::new();
    for d in &req.databases {
        let (exists, _) = db_exists(&pool, &d.target).await?;
        if exists {
            if d.if_exists != "replace" {
                bail!("Database '{}' already exists here. Choose another name or allow replacing it.", d.target);
            }
            ctx.log(&format!("Replacing existing database {}", d.target)).await;
            sqlx::raw_sql(sqlx::AssertSqlSafe(format!("DROP DATABASE {}", ident(&d.target)))).execute(&pool).await?;
        }
        let r = remote_dbs[&d.source];
        let cs = r["charset"].as_str().filter(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')).unwrap_or("utf8mb4");
        // MySQL 8's default collation does not exist here; use the matching MariaDB one.
        let co = match r["collation"].as_str() {
            Some(c) if super::sanitize::map_collation(&c.to_ascii_lowercase()).is_some() => super::sanitize::map_collation(&c.to_ascii_lowercase()).unwrap_or("utf8mb4_unicode_ci").to_string(),
            Some(c) if c.chars().all(|x| x.is_ascii_alphanumeric() || x == '_') && !c.is_empty() => c.to_string(),
            _ => "utf8mb4_unicode_ci".into(),
        };
        let cs = if cs == "utf8mb3" { "utf8mb3" } else { cs };
        let sql = format!("CREATE DATABASE {} CHARACTER SET {cs} COLLATE {co}", ident(&d.target));
        if sqlx::raw_sql(sqlx::AssertSqlSafe(sql)).execute(&pool).await.is_err() {
            sqlx::raw_sql(sqlx::AssertSqlSafe(format!("CREATE DATABASE {} CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci", ident(&d.target)))).execute(&pool).await.context("creating the target database")?;
        }
        cfg.allowed_dbs.insert(d.source.clone());
        cfg.rename.insert(d.source.clone(), d.target.clone());
        targets.push(d.target.clone());
    }
    let known = local_accounts(st).await;
    let (fu, fh, found) = definer_fallback(st, req.definer_fallback.as_deref(), &targets).await;
    if req.definer == "auto" && !found {
        ctx.log("Views and routines whose owner does not exist here will belong to the panel's administrator account (no other account has privileges on the new databases yet).").await;
    }
    let cfg_fallback = (fu.clone(), fh.clone());
    cfg.definer = definer_policy(&req.definer, known, (fu, fh));

    // ---- copy
    ctx.step(8, "Copying the data").await;
    let mut dump_args = conn_args(&req.conn, &ca, false);
    dump_args.extend(
        ["--single-transaction", "--quick", "--hex-blob", "--routines", "--events", "--triggers", "--default-character-set=utf8mb4", "--skip-add-locks", "--net-buffer-length=1048576", "--max-allowed-packet=1G", "--databases"].iter().map(|s| s.to_string()),
    );
    dump_args.extend(req.databases.iter().map(|d| d.source.clone()));
    let client_args = local_client_args(None, req.continue_on_error);
    let header = session_header(req.lenient_mode, req.write_binlog, req.batch_commit);
    let pwd = req.conn.password.clone();
    let counter = Arc::new(AtomicU64::new(0));
    let (c2, cancel2) = (counter.clone(), cancel.clone());
    let handle = tokio::task::spawn_blocking(move || dump_and_load(&dump_args, &pwd, cfg, &header, &client_args, cancel2, c2));
    tokio::pin!(handle);
    let started = std::time::Instant::now();
    let mut last = 0i64;
    let (res, dumped) = loop {
        tokio::select! {
            r = &mut handle => break r??,
            _ = tokio::time::sleep(Duration::from_secs(2)) => {
                let read = counter.load(Ordering::Relaxed) as i64;
                let pct = 8 + (read * 82 / est.max(1)).min(82);
                ctx.progress(pct, Some("Copying the data")).await;
                if pct / 10 != last / 10 {
                    last = pct;
                    ctx.log(&format!("{} received ({}s)", crate::alerts::bytes(read as u64), started.elapsed().as_secs())).await;
                }
            }
        }
    };
    let elapsed = started.elapsed().as_secs();
    for l in dumped.stderr.iter().chain(res.errors.iter()).take(40) {
        ctx.log_stream("err", l).await;
    }
    if res.cancelled {
        bail!("Cancelled. Whatever was copied so far stays in the new database(s); drop them if you do not want them.");
    }
    if !dumped.ok {
        let why = dumped.stderr.iter().find(|l| l.contains("ERROR") || l.contains("rror") || l.contains("mariadb-dump:")).or_else(|| dumped.stderr.first()).cloned().unwrap_or_else(|| "Reading from the source failed".into());
        if res.bytes_in < 4096 {
            // nothing real arrived: do not leave empty databases behind
            for t in &targets {
                let _ = sqlx::raw_sql(sqlx::AssertSqlSafe(format!("DROP DATABASE IF EXISTS {}", ident(t)))).execute(&pool).await;
            }
            bail!("{why}. Nothing was copied and the new databases were removed again.");
        }
        bail!("{why}. The copy stopped; what arrived so far stays in the new database(s).");
    }
    if let Some(v) = &res.violation {
        bail!("The copy was stopped because the source sent something not allowed: {v}.");
    }
    let error_lines: Vec<&String> = res.errors.iter().filter(|l| l.starts_with("ERROR")).collect();
    if !res.client_ok && !req.continue_on_error {
        bail!("{}. What arrived so far stays in the new database(s).", super::first_error(&res.errors).unwrap_or_else(|| "Loading failed".into()));
    }

    // ---- accounts
    let mut users_report = json!([]);
    if !req.users.is_empty() {
        ctx.step(91, "Copying accounts").await;
        users_report = copy_users(st, ctx, &pool, &req.conn, &ca, &req.users, &cfg_rename(&req.databases)).await;
    }

    // ---- verify
    let mut verification = Value::Null;
    if req.verify {
        ctx.step(94, "Comparing row counts").await;
        verification = verify(st, ctx, &pool, &req.conn, &ca, &req.databases).await;
    }
    let summary = summarise(st, &targets).await;
    Ok(json!({
        "kind": "remote",
        "source": { "host": req.conn.host, "version": scan["server"]["version"], "flavor": scan["server"]["flavor"] },
        "elapsed_secs": elapsed,
        "bytes_received": res.bytes_in,
        "databases": summary,
        "fixes": { "collations": res.report.collations, "version_comments_removed": res.report.version_comments_removed, "definers_rewritten": res.report.definers_rewritten, "dropped": res.report.dropped },
        "warnings": res.report.warnings,
        "definer_fallback": definer_note(&req.definer, found, &cfg_fallback, res.report.definers_rewritten),
        "users": users_report,
        "verification": verification,
        "error_count": error_lines.len(),
        "errors": error_lines.iter().take(50).collect::<Vec<_>>(),
    }))
}

fn cfg_rename(dbs: &[RemoteDb]) -> HashMap<String, String> {
    dbs.iter().map(|d| (d.source.clone(), d.target.clone())).collect()
}

/// Run `mariadb-dump` against the source and feed it through the filter into the local client.
fn dump_and_load(dump_args: &[String], password: &str, cfg: Config, header: &str, client_args: &[String], cancel: Arc<AtomicBool>, counter: Arc<AtomicU64>) -> Result<(super::PipeResult, Dumped)> {
    let mut dump = StdCommand::new("mariadb-dump").args(dump_args).env("MYSQL_PWD", password).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().context("starting mariadb-dump")?;
    let out = dump.stdout.take().context("dump stdout")?;
    let err = dump.stderr.take().context("dump stderr")?;
    let lines: Arc<Mutex<Vec<String>>> = Default::default();
    let l2 = lines.clone();
    let t = std::thread::spawn(move || {
        for line in std::io::BufReader::new(err).lines().map_while(|l| l.ok()) {
            let mut v = l2.lock().unwrap();
            if v.len() < 200 {
                v.push(line);
            }
        }
    });
    struct Counting(std::process::ChildStdout, Arc<AtomicU64>);
    impl Read for Counting {
        fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
            let n = self.0.read(b)?;
            self.1.fetch_add(n as u64, Ordering::Relaxed);
            Ok(n)
        }
    }
    let res = pipe_to_client(Box::new(Counting(out, counter.clone())), cfg, header, client_args, cancel, Arc::new(AtomicU64::new(0)));
    let _ = dump.kill();
    let status = dump.wait();
    let _ = t.join();
    let res = res?;
    // `kill` makes a finished dump look failed, so judge by what the pipe saw and the stderr text.
    let stderr = lines.lock().unwrap().clone();
    let dump_failed = stderr.iter().any(|l| l.contains("Got error") || l.contains("ERROR") || l.contains("mariadb-dump:")) && !status.map(|s| s.success()).unwrap_or(false);
    Ok((res, Dumped { ok: !dump_failed, stderr }))
}

// ------------------------------------------------------------ accounts

/// Grants that apply to databases we copied, with names mapped, as local statements.
fn convert_grants(lines: &[String], rename: &HashMap<String, String>, user: &str, host: &str) -> Vec<String> {
    let re = regex::Regex::new(r"(?i)^GRANT (.+?) ON (.+?) TO ").unwrap();
    let scope = regex::Regex::new(r"^`((?:[^`]|``)+)`\.(\*|`(?:[^`]|``)+`)$").unwrap();
    let allowed: HashSet<&str> = DB_PRIVILEGES.iter().copied().collect();
    let mut out = Vec::new();
    for line in lines {
        let Some(c) = re.captures(line) else { continue };
        let Some(s) = scope.captures(c[2].trim()) else { continue };
        let db = s[1].replace("``", "`").replace("\\_", "_").replace("\\%", "%");
        let Some(target) = rename.get(&db) else { continue };
        let privs: Vec<String> = c[1].split(',').map(|p| p.trim().to_uppercase()).filter(|p| allowed.contains(p.as_str()) || p == "ALL PRIVILEGES" || p == "ALL").map(|p| if p == "ALL" { "ALL PRIVILEGES".into() } else { p }).collect();
        if privs.is_empty() {
            continue;
        }
        let object = if &s[2] == "*" { format!("{}.*", ident(target)) } else { format!("{}.{}", ident(target), &s[2]) };
        let grant_opt = if line.to_uppercase().contains("WITH GRANT OPTION") { " WITH GRANT OPTION" } else { "" };
        out.push(format!("GRANT {} ON {object} TO {}{grant_opt}", privs.join(", "), account(user, host)));
    }
    out
}

async fn copy_users(st: &AppState, ctx: &JobCtx, pool: &sqlx::MySqlPool, conn: &Conn, ca: &Temp, wanted: &[String], rename: &HashMap<String, String>) -> Value {
    let mut report = Vec::new();
    for spec in wanted {
        let Some((user, host)) = spec.rsplit_once('@') else { continue };
        let (user, host) = (user.to_string(), host.to_string());
        let mut entry = json!({ "user": user, "host": host, "status": "", "note": "" });
        let outcome: Result<(String, String)> = async {
            if is_protected_user(&user) {
                bail!("protected account, skipped");
            }
            crate::mariadb::sqlutil::validate_user(&user)?;
            crate::mariadb::sqlutil::validate_host(&host)?;
            let q = format!("SELECT plugin, authentication_string FROM mysql.user WHERE User = {} AND Host = {}", literal(&user), literal(&host));
            let row = query(st, conn, ca, &q, 20).await?.into_iter().next().ok_or_else(|| anyhow!("account not found on the source"))?;
            let (plugin, hash) = (row.first().cloned().unwrap_or_default(), row.get(1).cloned().unwrap_or_default());
            let exists: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM mysql.user WHERE User = ? AND Host = ?").bind(&user).bind(&host).fetch_one(pool).await?;
            if exists > 0 {
                bail!("an account with this name already exists here; left unchanged");
            }
            let acct = account(&user, &host);
            let portable = (plugin == "mysql_native_password" || plugin.is_empty()) && hash.starts_with('*') && hash.len() == 41;
            let (stmt, status) = if portable {
                (format!("CREATE USER {acct} IDENTIFIED BY PASSWORD {}", literal(&hash)), "copied with its password")
            } else {
                // MySQL 8's default hash can't be moved; the account exists but can't sign in until a password is set.
                (format!("CREATE USER {acct} IDENTIFIED BY {}", literal(&crate::util::random_password(24))), "created locked: set a new password")
            };
            sqlx::raw_sql(sqlx::AssertSqlSafe(stmt)).execute(pool).await?;
            if !portable {
                let _ = sqlx::raw_sql(sqlx::AssertSqlSafe(format!("ALTER USER {acct} ACCOUNT LOCK"))).execute(pool).await;
            }
            let grants: Vec<String> = query(st, conn, ca, &format!("SHOW GRANTS FOR {}@{}", literal(&user), literal(&host)), 20).await?.into_iter().map(|r| r.join("\t")).collect();
            let stmts = convert_grants(&grants, rename, &user, &host);
            let n = stmts.len();
            for g in stmts {
                if let Err(e) = sqlx::raw_sql(sqlx::AssertSqlSafe(g)).execute(pool).await {
                    ctx.log_stream("err", &format!("grant for {user}@{host} failed: {e}")).await;
                }
            }
            Ok((status.to_string(), format!("{n} database privilege(s) carried over")))
        }
        .await;
        match outcome {
            Ok((s, n)) => {
                entry["status"] = json!(s);
                entry["note"] = json!(n);
            }
            Err(e) => {
                entry["status"] = json!("skipped");
                entry["note"] = json!(format!("{e:#}"));
            }
        }
        report.push(entry);
    }
    Value::Array(report)
}

// ------------------------------------------------------------ verification

async fn verify(st: &AppState, ctx: &JobCtx, pool: &sqlx::MySqlPool, conn: &Conn, ca: &Temp, dbs: &[RemoteDb]) -> Value {
    let started = std::time::Instant::now();
    let budget = Duration::from_secs(10 * 60);
    let mut rows = Vec::new();
    let (mut checked, mut matching, mut differing, mut skipped) = (0, 0, 0, 0);
    for d in dbs {
        let tables: Vec<String> = sqlx::query_scalar("SELECT TABLE_NAME FROM information_schema.TABLES WHERE TABLE_SCHEMA = ? AND TABLE_TYPE = 'BASE TABLE' ORDER BY 1").bind(&d.target).fetch_all(pool).await.unwrap_or_default();
        for t in tables {
            if started.elapsed() > budget {
                skipped += 1;
                continue;
            }
            let local: Option<i64> = sqlx::query_scalar(sqlx::AssertSqlSafe(format!("SELECT COUNT(*) FROM {}.{}", ident(&d.target), ident(&t)))).fetch_one(pool).await.ok();
            let remote = query(st, conn, ca, &format!("SELECT COUNT(*) FROM {}.{}", ident(&d.source), ident(&t)), 120).await.ok().and_then(|r| r.first().and_then(|c| c.first().map(|s| num(s))));
            checked += 1;
            let status = match (local, remote) {
                (Some(a), Some(b)) if a == b => {
                    matching += 1;
                    "match"
                }
                (Some(_), Some(_)) => {
                    differing += 1;
                    "differs"
                }
                _ => {
                    skipped += 1;
                    checked -= 1;
                    "unknown"
                }
            };
            // list everything that is not a clean match, plus a few matches for reassurance
            if status != "match" || rows.len() < 20 {
                rows.push(json!({ "database": d.target, "table": t, "source_rows": remote, "local_rows": local, "status": status }));
            }
        }
    }
    ctx.log(&format!("Row counts: {matching} of {checked} table(s) match{}", if differing > 0 { format!(", {differing} differ (the source may have changed since the snapshot)") } else { String::new() })).await;
    json!({ "checked": checked, "matching": matching, "differing": differing, "skipped": skipped, "tables": rows })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grants_are_mapped_and_filtered() {
        let mut rename = HashMap::new();
        rename.insert("my_shop".to_string(), "shop2".to_string());
        let lines = vec![
            "GRANT USAGE ON *.* TO `app`@`%`".to_string(),
            "GRANT SELECT, INSERT, UPDATE ON `my\\_shop`.* TO `app`@`%`".to_string(),
            "GRANT ALL PRIVILEGES ON `other`.* TO `app`@`%`".to_string(),
            "GRANT SELECT ON `my\\_shop`.`orders` TO `app`@`%` WITH GRANT OPTION".to_string(),
            "GRANT XA_RECOVER_ADMIN ON *.* TO `app`@`%`".to_string(),
        ];
        let out = convert_grants(&lines, &rename, "app", "%");
        assert_eq!(out.len(), 2, "{out:?}");
        assert_eq!(out[0], "GRANT SELECT, INSERT, UPDATE ON `shop2`.* TO 'app'@'%'");
        assert!(out[1].contains("`shop2`.`orders`") && out[1].ends_with("WITH GRANT OPTION"));
    }

    #[test]
    fn connection_is_validated() {
        let ok = Conn { host: "db.example.com".into(), port: 3306, user: "u".into(), password: "p".into(), tls: "encrypted".into(), ca: None };
        assert!(ok.validate().is_ok());
        assert!(Conn { host: "x; rm -rf /".into(), ..ok.clone() }.validate().is_err());
        assert!(Conn { host: "".into(), ..ok.clone() }.validate().is_err());
        assert!(Conn { tls: "maybe".into(), ..ok.clone() }.validate().is_err());
        assert!(Conn { ca: Some("not a cert".into()), ..ok.clone() }.validate().is_err());
        assert!(Conn { user: "a\nb".into(), ..ok }.validate().is_err());
    }

    #[test]
    fn errors_are_explained() {
        let c = Conn { host: "h".into(), port: 3306, user: "u".into(), password: "p".into(), tls: "encrypted".into(), ca: None };
        assert!(explain("ERROR 2002 (HY000): Can't connect", Some("1.2.3.4".into()), &c).contains("1.2.3.4"));
        assert!(explain("ERROR 1045 (28000): Access denied", None, &c).contains("user name or password"));
        assert!(explain("ERROR 2026 (HY000): TLS/SSL error", None, &c).contains("encrypted connection failed"));
    }
}
