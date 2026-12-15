//! GTID master/replica replication.
//!
//! Primary side: `join` creates a replication account limited to the replica's IP, opens
//! the database port for that address only and hands out a snapshot ticket.
//! Replica side: `connect` downloads a consistent snapshot over the pinned HTTPS channel,
//! loads it, and starts replication from the exact GTID position of that snapshot.

use super::{cluster_cnf_path, open_ports, pinned_client, row_json, Token};
use crate::firewall::model::Proto;
use crate::jobs::JobCtx;
use crate::mariadb::sqlutil::{account, literal};
use crate::state::AppState;
use crate::util::random_token;
use anyhow::{anyhow, bail, Context, Result};
use futures::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::io::Write;

pub const JOB_KIND: &str = "cluster.replica";
const SYSTEM_DBS: [&str; 4] = ["mysql", "information_schema", "performance_schema", "sys"];

#[derive(Serialize, Deserialize)]
pub struct JoinInfo {
    pub port: u16,
    pub user: String,
    pub password: String,
    pub ticket: String,
    pub primary_server_id: i64,
    pub version: String,
}

// ------------------------------------------------------------ primary side

pub async fn join(st: &AppState, caller: std::net::IpAddr) -> Result<JoinInfo> {
    let pool = st.mariadb.pool().await.context("MariaDB is not running on the primary")?;
    let user = format!("mdbpanel_repl_{}", random_token::<4>());
    let password = random_token::<24>();
    let host = caller.to_string();
    let acct = account(&user, &host);
    for sql in [
        format!("CREATE USER {acct} IDENTIFIED BY {}", literal(&password)),
        format!("GRANT REPLICATION SLAVE ON *.* TO {acct}"),
    ] {
        sqlx::raw_sql(sqlx::AssertSqlSafe(sql)).execute(&pool).await.context("creating the replication account")?;
    }
    let port = server_port(&pool).await;
    open_ports(st, Proto::Tcp, &port.to_string(), &host, &format!("mdbpanel-repl {host}")).await?;
    let (server_id, version): (i64, String) = sqlx::query_as("SELECT CAST(@@server_id AS SIGNED), VERSION()").fetch_one(&pool).await?;
    Ok(JoinInfo { port, user, password, ticket: super::create_snapshot_ticket(st).await?, primary_server_id: server_id, version })
}

pub async fn server_port(pool: &sqlx::MySqlPool) -> u16 {
    sqlx::query_scalar::<_, i64>("SELECT CAST(@@port AS SIGNED)").fetch_one(pool).await.ok().and_then(|p| u16::try_from(p).ok()).unwrap_or(3306)
}

/// Arguments for the dump process that serves `part` ("data" or "users").
pub async fn dump_args(st: &AppState, part: &str) -> Result<Vec<String>> {
    match part {
        "users" => Ok(vec!["--protocol=socket".into(), "-uroot".into(), "--system=users".into(), "--insert-ignore".into()]),
        "data" => {
            let pool = st.mariadb.pool().await?;
            let dbs: Vec<String> = sqlx::query_scalar("SELECT SCHEMA_NAME FROM information_schema.SCHEMATA ORDER BY 1").fetch_all(&pool).await?;
            let dbs: Vec<String> = dbs.into_iter().filter(|d| !SYSTEM_DBS.contains(&d.as_str())).collect();
            let mut a: Vec<String> = ["--protocol=socket", "-uroot", "--single-transaction", "--master-data=2", "--gtid", "--routines", "--events", "--triggers", "--add-drop-database", "--default-character-set=utf8mb4"]
                .iter()
                .map(|s| s.to_string())
                .collect();
            if dbs.is_empty() {
                // Nothing to copy; still emit the GTID position.
                a.push("--no-data".into());
                a.push("--databases".into());
                a.push("mysql".into());
                a.push("--ignore-table=mysql.global_priv".into());
            } else {
                a.push("--databases".into());
                a.extend(dbs);
            }
            Ok(a)
        }
        _ => bail!("unknown snapshot part"),
    }
}

/// Remove a replication account and its firewall rule.
pub async fn revoke(st: &AppState, user: &str, host: &str) -> Result<()> {
    if !user.starts_with("mdbpanel_repl_") {
        bail!("Not a replication account");
    }
    let pool = st.mariadb.pool().await?;
    sqlx::raw_sql(sqlx::AssertSqlSafe(format!("DROP USER IF EXISTS {}", account(user, host)))).execute(&pool).await?;
    // Close the port again if no other account uses this address.
    let others: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM mysql.user WHERE User LIKE 'mdbpanel\\_repl\\_%' AND Host = ?").bind(host).fetch_one(&pool).await.unwrap_or(1);
    if others == 0 {
        super::close_ports(st, Proto::Tcp, &server_port(&pool).await.to_string(), host, &format!("mdbpanel-repl {host}")).await;
    }
    Ok(())
}

// ------------------------------------------------------------ replica side

async fn download(client: &reqwest::Client, url: &str, secret: &str, dest: &std::path::Path) -> Result<u64> {
    let res = client.get(url).bearer_auth(secret).send().await.with_context(|| format!("connecting to {url}"))?;
    if !res.status().is_success() {
        bail!("the primary refused the snapshot request (HTTP {})", res.status());
    }
    let mut file = std::fs::File::create(dest)?;
    let mut n = 0u64;
    let mut s = res.bytes_stream();
    while let Some(c) = s.next().await {
        let c = c?;
        n += c.len() as u64;
        file.write_all(&c)?;
    }
    Ok(n)
}

async fn mariadb_apply(ctx: &JobCtx, file: &std::path::Path) -> Result<()> {
    let f = std::fs::File::open(file)?;
    let out = tokio::process::Command::new("mariadb")
        .args(["--protocol=socket", "-uroot", "--default-character-set=utf8mb4", "--binary-mode", "--init-command=SET sql_log_bin=0, FOREIGN_KEY_CHECKS=0, UNIQUE_CHECKS=0"])
        .stdin(std::process::Stdio::from(f))
        .output()
        .await?;
    for l in String::from_utf8_lossy(&out.stderr).lines().take(30) {
        ctx.log_stream("err", l).await;
    }
    if !out.status.success() {
        bail!("loading the snapshot failed ({})", out.status);
    }
    Ok(())
}

fn tail_lossy(path: &std::path::Path, max: u64) -> Result<String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(path)?;
    let len = f.metadata()?.len();
    f.seek(SeekFrom::Start(len.saturating_sub(max)))?;
    let mut buf = Vec::new();
    f.read_to_end(&mut buf)?;
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

pub fn parse_gtid(dump: &str) -> Option<String> {
    let re = regex::Regex::new(r"SET GLOBAL gtid_slave_pos='([^']*)'").ok()?;
    re.captures(dump).map(|c| c[1].to_string())
}

pub async fn connect(st: AppState, ctx: JobCtx, token: Token) -> Result<()> {
    if st.mariadb.server_binary().is_none() {
        bail!("Install MariaDB first");
    }
    let client = pinned_client(&token.fp, 1800)?;
    let pool = st.mariadb.pool().await?;

    ctx.step(5, &format!("Contacting the primary at {}", token.u)).await;
    let res = client.post(format!("{}/api/cluster/node/join", token.u)).bearer_auth(&token.s).json(&json!({ "purpose": "replica" })).send().await.context("The primary is not reachable — check its address and that the panel port is open")?;
    if !res.status().is_success() {
        let body = res.text().await.unwrap_or_default();
        bail!("The primary rejected the pairing token (it may have expired or been used already): {}", body.trim());
    }
    let info: JoinInfo = res.json().await.context("unexpected answer from the primary")?;
    ctx.log(&format!("Primary runs MariaDB {} (server_id {})", info.version, info.primary_server_id)).await;
    let local_id: i64 = sqlx::query_scalar("SELECT CAST(@@server_id AS SIGNED)").fetch_one(&pool).await?;
    if local_id == info.primary_server_id {
        bail!("This server has the same server_id as the primary ({local_id}); replication needs different ids");
    }

    let dir = st.cfg.data_dir.join("tmp");
    std::fs::create_dir_all(&dir)?;
    let (data, users) = (dir.join("replica-data.sql"), dir.join("replica-users.sql"));
    ctx.step(15, "Downloading a consistent snapshot of the primary").await;
    let n = download(&client, &format!("{}/api/cluster/node/snapshot?part=data&ticket={}", token.u, info.ticket), &token.s, &data).await?;
    // Only the tail matters (GTID position and the completion marker); the body may hold binary data.
    let text = tail_lossy(&data, 64 * 1024).context("reading the snapshot")?;
    if !text.contains("-- Dump completed") {
        bail!("The snapshot was cut short — nothing was changed on this server. Try again.");
    }
    let gtid = parse_gtid(&text).ok_or_else(|| anyhow!("The snapshot has no GTID position (is the binary log enabled on the primary?)"))?;
    ctx.log(&format!("Snapshot: {} MiB, replication will start at GTID {gtid}", n / 1024 / 1024)).await;
    drop(text);
    download(&client, &format!("{}/api/cluster/node/snapshot?part=users&ticket={}", token.u, info.ticket), &token.s, &users).await?;
    let users_sql = crate::backup::restore::filter_users_sql(&String::from_utf8_lossy(&std::fs::read(&users)?));
    std::fs::write(&users, format!("{users_sql}\nFLUSH PRIVILEGES;\n"))?;

    ctx.step(45, "Stopping any previous replication").await;
    let _ = sqlx::raw_sql("STOP SLAVE").execute(&pool).await;
    let _ = sqlx::raw_sql("RESET SLAVE ALL").execute(&pool).await;

    ctx.step(55, "Loading the snapshot (this replaces databases with the same names)").await;
    mariadb_apply(&ctx, &data).await?;
    ctx.step(75, "Loading database users").await;
    mariadb_apply(&ctx, &users).await?;
    let _ = std::fs::remove_file(&data);
    let _ = std::fs::remove_file(&users);

    ctx.step(82, "Starting replication").await;
    // The replica's own history is replaced by the primary's.
    sqlx::raw_sql("RESET MASTER").execute(&pool).await.context("resetting the local binary log")?;
    let _ = st.backups.new_epoch().await;
    sqlx::raw_sql(sqlx::AssertSqlSafe(format!("SET GLOBAL gtid_slave_pos = {}", literal(&gtid)))).execute(&pool).await.context("setting the GTID position")?;
    let change = format!(
        "CHANGE MASTER TO MASTER_HOST={}, MASTER_PORT={}, MASTER_USER={}, MASTER_PASSWORD={}, MASTER_USE_GTID=slave_pos, MASTER_CONNECT_RETRY=10",
        literal(&token.host()),
        info.port,
        literal(&info.user),
        literal(&info.password)
    );
    sqlx::raw_sql(sqlx::AssertSqlSafe(change)).execute(&pool).await.context("configuring the primary connection")?;
    set_read_only(&st, true).await?;
    sqlx::raw_sql("START SLAVE").execute(&pool).await.context("starting replication")?;

    ctx.step(90, "Waiting for the replica to catch up").await;
    let mut last = String::new();
    for _ in 0..30 {
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        let s = slave_status(&pool).await;
        if let Some(s) = &s {
            let (io, sql) = (s["Slave_IO_Running"].as_str().unwrap_or(""), s["Slave_SQL_Running"].as_str().unwrap_or(""));
            if io == "Yes" && sql == "Yes" {
                crate::db::set_setting(&st.db, "cluster.role", "replica").await?;
                crate::db::set_setting(&st.db, "cluster.primary", &format!("{}:{}", token.host(), info.port)).await?;
                ctx.log(&format!("Replication is running (lag {} s)", s["Seconds_Behind_Master"])).await;
                return Ok(());
            }
            last = [s["Last_IO_Error"].as_str().unwrap_or(""), s["Last_SQL_Error"].as_str().unwrap_or("")].join(" ").trim().to_string();
            if !last.is_empty() {
                break;
            }
        }
    }
    bail!("Replication did not start{}", if last.is_empty() { String::new() } else { format!(": {last}") })
}

pub async fn slave_status(pool: &sqlx::MySqlPool) -> Option<serde_json::Map<String, Value>> {
    let rows = sqlx::query("SHOW SLAVE STATUS").fetch_all(pool).await.ok()?;
    rows.first().map(row_json)
}

/// Make this server a read-only replica (or a normal primary again), persistently.
///
/// A replica gets its own GTID domain for local writes. Without it, an administrative write on
/// the replica (CREATE USER, a phpMyAdmin sign-on account…) would take a GTID in the primary's
/// domain and `gtid_strict_mode` would then reject the primary's next transaction.
pub async fn set_read_only(st: &AppState, on: bool) -> Result<()> {
    let path = cluster_cnf_path(&st.mariadb);
    let pool = st.mariadb.pool().await?;
    if on {
        let id: i64 = sqlx::query_scalar("SELECT CAST(@@server_id AS SIGNED)").fetch_one(&pool).await?;
        std::fs::write(&path, format!("# Managed by mdbpanel — this server is a replica.\n[mariadbd]\nread_only = ON\ngtid_domain_id = {id}\n"))?;
        sqlx::raw_sql(sqlx::AssertSqlSafe(format!("SET GLOBAL gtid_domain_id = {id}"))).execute(&pool).await?;
        sqlx::raw_sql("SET GLOBAL read_only = 1").execute(&pool).await?;
    } else {
        let _ = std::fs::remove_file(&path);
        sqlx::raw_sql("SET GLOBAL read_only = 0").execute(&pool).await?;
        sqlx::raw_sql("SET GLOBAL gtid_domain_id = 0").execute(&pool).await?;
    }
    Ok(())
}

pub async fn stop(st: &AppState) -> Result<()> {
    sqlx::raw_sql("STOP SLAVE").execute(&st.mariadb.pool().await?).await?;
    Ok(())
}

pub async fn start(st: &AppState) -> Result<()> {
    sqlx::raw_sql("START SLAVE").execute(&st.mariadb.pool().await?).await?;
    Ok(())
}

/// Stop replicating and accept writes: this server becomes a standalone primary.
pub async fn promote(st: &AppState) -> Result<()> {
    let pool = st.mariadb.pool().await?;
    let _ = sqlx::raw_sql("STOP SLAVE").execute(&pool).await;
    sqlx::raw_sql("RESET SLAVE ALL").execute(&pool).await.context("detaching from the primary")?;
    set_read_only(st, false).await?;
    crate::db::set_setting(&st.db, "cluster.role", "standalone").await?;
    sqlx::query("DELETE FROM settings WHERE key = 'cluster.primary'").execute(&st.db).await?;
    Ok(())
}

pub async fn status(st: &AppState) -> Result<Value> {
    let role = super::role(st).await;
    let pool = match st.mariadb.pool().await {
        Ok(p) => p,
        Err(e) => return Ok(json!({ "role": role, "error": format!("{e:#}") })),
    };
    let var = |name: &'static str| {
        let pool = pool.clone();
        async move { sqlx::query_scalar::<_, String>(sqlx::AssertSqlSafe(format!("SELECT CAST(@@{name} AS CHAR)"))).fetch_one(&pool).await.ok() }
    };
    let slave = slave_status(&pool).await;
    let master_file = sqlx::query("SHOW MASTER STATUS").fetch_all(&pool).await.ok().and_then(|r| r.first().map(row_json));
    let connected: Vec<Value> = sqlx::query("SELECT ID, HOST, TIME FROM information_schema.PROCESSLIST WHERE COMMAND LIKE 'Binlog Dump%'")
        .fetch_all(&pool)
        .await
        .unwrap_or_default()
        .iter()
        .map(|r| Value::Object(row_json(r)))
        .collect();
    let accounts: Vec<Value> = sqlx::query("SELECT User, Host FROM mysql.user WHERE User LIKE 'mdbpanel\\_repl\\_%' ORDER BY 1")
        .fetch_all(&pool)
        .await
        .unwrap_or_default()
        .iter()
        .map(|r| Value::Object(row_json(r)))
        .collect();
    // A standalone server that has replicas attached is the primary of a replication setup.
    let role = if role == "standalone" && (!connected.is_empty() || !accounts.is_empty()) { "primary".to_string() } else { role };
    Ok(json!({
        "role": role,
        "read_only": matches!(var("read_only").await.as_deref(), Some("1") | Some("ON")),
        "server_id": var("server_id").await,
        "gtid_binlog_pos": var("gtid_binlog_pos").await,
        "gtid_current_pos": var("gtid_current_pos").await,
        "primary_address": crate::db::get_setting(&st.db, "cluster.primary").await?,
        "replica": slave,
        "binlog": master_file,
        "connected_replicas": connected,
        "accounts": accounts,
    }))
}
