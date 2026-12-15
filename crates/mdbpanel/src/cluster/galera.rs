//! Galera multi-master clustering.
//!
//! The first node bootstraps a new cluster; further nodes join with a one-time pairing token,
//! receive a full copy of the data from an existing node (SST, mariabackup) and then stay in sync.
//! Everything the cluster needs — packages, firewall ports, the SST account and the
//! `wsrep_*` settings — is prepared by the panel.

use super::{cluster_cnf_path, open_ports, pinned_client, row_json, Token};
use crate::firewall::model::Proto;
use crate::jobs::JobCtx;
use crate::mariadb::sqlutil::{account, literal};
use crate::osinfo::{OsFamily, OsInfo};
use crate::state::AppState;
use crate::util::random_token;
use anyhow::{anyhow, bail, Context, Result};
use serde_json::{json, Value};
use std::path::PathBuf;

pub const JOB_KIND: &str = "cluster.galera";
pub const SST_USER: &str = "mdbpanel_sst";
const K_NAME: &str = "galera.cluster_name";
const K_SST: &str = "galera.sst_password";
const K_NODES: &str = "galera.nodes";

pub fn galera_cnf_path(mdb: &crate::mariadb::MariaDb) -> PathBuf {
    cluster_cnf_path(mdb).with_file_name("92-mdbpanel-galera.cnf")
}

/// Plain IPv4/hostname only; this ends up inside a config file.
fn clean_host(h: &str) -> Result<String> {
    let h = h.trim();
    if h.is_empty() || h.len() > 253 || !h.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-')) {
        bail!("'{h}' is not a usable node address (use an IPv4 address or hostname)");
    }
    Ok(h.to_string())
}

fn clean_name(n: &str) -> Result<String> {
    let n = n.trim();
    if n.is_empty() || n.len() > 40 || !n.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')) {
        bail!("Cluster name may only contain letters, digits, '-' and '_'");
    }
    Ok(n.to_string())
}

fn provider_path(os: &OsInfo) -> Option<String> {
    let first = crate::mariadb::baseconfig::galera_provider(os).to_string();
    [first.as_str(), "/usr/lib/galera/libgalera_smm.so", "/usr/lib64/galera-4/libgalera_smm.so", "/usr/lib/galera-4/libgalera_smm.so"]
        .iter()
        .find(|p| std::path::Path::new(p).exists())
        .map(|p| p.to_string())
}

async fn have(cmd: &str) -> bool {
    tokio::process::Command::new("sh").args(["-c", &format!("command -v {cmd}")]).output().await.map(|o| o.status.success()).unwrap_or(false)
}

/// Install what Galera needs next to MariaDB: the wsrep provider and the SST helpers.
pub async fn prepare_packages(ctx: &JobCtx, os: &OsInfo) -> Result<String> {
    let mut missing: Vec<&str> = Vec::new();
    for c in ["socat", "lsof"] {
        if !have(c).await {
            missing.push(c);
        }
    }
    if provider_path(os).is_none() {
        missing.push("galera-4");
    }
    // The state-transfer scripts (wsrep_sst_*) live in their own package.
    if !have("wsrep_sst_mariabackup").await {
        missing.push(if os.family == OsFamily::Rhel { "MariaDB-server-galera" } else { "mariadb-server-galera" });
    }
    if !missing.is_empty() {
        ctx.log(&format!("Installing {}", missing.join(", "))).await;
        match os.family {
            OsFamily::Rhel => {
                let mut args = vec!["install", "-y", "-q"];
                args.extend(missing.iter().copied());
                ctx.run("dnf", &args).await?;
            }
            _ => {
                let mut args = vec!["install", "-y", "-qq"];
                args.extend(missing.iter().copied());
                ctx.run_env("apt-get", &args, &[("DEBIAN_FRONTEND", "noninteractive"), ("NEEDRESTART_MODE", "l")]).await?;
            }
        }
    }
    let provider = provider_path(os).ok_or_else(|| anyhow!("The Galera library (galera-4) is not installed and could not be installed"))?;
    if !have("wsrep_sst_mariabackup").await {
        bail!("The Galera state-transfer scripts are missing even after installing the Galera package");
    }
    if !have("mariabackup").await && !std::path::Path::new("/usr/bin/mariabackup").exists() {
        bail!("mariabackup is missing — install the MariaDB backup package first");
    }
    Ok(provider)
}

fn render_cnf(provider: &str, cluster: &str, nodes: &[String], me: &str, node_name: &str, sst_password: &str) -> String {
    let addr = nodes.join(",");
    format!(
        "# Managed by mdbpanel — this server is a Galera cluster node.\n\
[mariadbd]\n\
binlog_format = ROW\n\
innodb_autoinc_lock_mode = 2\n\
default_storage_engine = InnoDB\n\
bind_address = 0.0.0.0\n\
\n\
[galera]\n\
wsrep_on = ON\n\
wsrep_provider = {provider}\n\
wsrep_cluster_name = {cluster}\n\
wsrep_cluster_address = gcomm://{addr}\n\
wsrep_node_address = {me}\n\
wsrep_node_name = {node_name}\n\
wsrep_sst_method = mariabackup\n\
wsrep_sst_auth = {SST_USER}:{sst_password}\n"
    )
}

fn write_cnf(mdb: &crate::mariadb::MariaDb, body: &str) -> Result<()> {
    let path = galera_cnf_path(mdb);
    std::fs::write(&path, body)?;
    // Holds the SST password: readable by root and the database server only.
    crate::config::set_mode(&path, 0o640);
    let _ = std::process::Command::new("chgrp").args(["mysql", &path.to_string_lossy()]).status();
    Ok(())
}

async fn open_cluster_ports(st: &AppState, peer: &str) -> Result<()> {
    let c = format!("mdbpanel-galera {peer}");
    // One rule per port: firewalld rules take a single port or range.
    for port in ["3306", "4567", "4568", "4444"] {
        open_ports(st, Proto::Tcp, port, peer, &c).await?;
    }
    open_ports(st, Proto::Udp, "4567", peer, &c).await?;
    Ok(())
}

async fn nodes(st: &AppState) -> Vec<String> {
    crate::db::get_setting(&st.db, K_NODES).await.ok().flatten().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

async fn wsrep(pool: &sqlx::MySqlPool) -> serde_json::Map<String, Value> {
    let mut m = serde_json::Map::new();
    for r in sqlx::query("SHOW GLOBAL STATUS LIKE 'wsrep%'").fetch_all(pool).await.unwrap_or_default() {
        let row = row_json(&r);
        if let (Some(k), Some(v)) = (row.get("Variable_name").and_then(|v| v.as_str()), row.get("Value")) {
            m.insert(k.to_string(), v.clone());
        }
    }
    m
}

/// Wait until this node is Synced in a cluster of at least `min_size`.
///
/// Polls through the local root socket: right after a state transfer the node carries the
/// donor's accounts, so the panel's own database login does not work yet.
async fn wait_synced(_st: &AppState, ctx: &JobCtx, min_size: i64, secs: u64) -> Result<()> {
    let start = std::time::Instant::now();
    let mut last = String::new();
    while start.elapsed().as_secs() < secs {
        tokio::time::sleep(std::time::Duration::from_secs(3)).await;
        let out = tokio::process::Command::new("mariadb")
            .args(["--protocol=socket", "-uroot", "-N", "-e", "SHOW GLOBAL STATUS WHERE Variable_name IN ('wsrep_local_state_comment','wsrep_cluster_size')"])
            .output()
            .await;
        let Ok(out) = out else { continue };
        if !out.status.success() {
            continue;
        }
        let text = String::from_utf8_lossy(&out.stdout);
        let val = |k: &str| text.lines().find_map(|l| l.strip_prefix(k).map(|v| v.trim().to_string())).unwrap_or_default();
        let state = val("wsrep_local_state_comment");
        let size: i64 = val("wsrep_cluster_size").parse().unwrap_or(0);
        if state != last {
            ctx.log(&format!("Node state: {state} (cluster size {size})")).await;
            last = state.clone();
        }
        if state == "Synced" && size >= min_size {
            return Ok(());
        }
    }
    bail!("The node did not reach the Synced state in time. Check the MariaDB log (journalctl -u mariadb).")
}

/// Start MariaDB as the seed of a new cluster. Works with any systemd unit layout
/// (`galera_new_cluster` is not shipped on every distribution).
async fn start_new_cluster(ctx: &JobCtx) -> Result<()> {
    ctx.run("systemctl", &["set-environment", "MYSQLD_OPTS=--wsrep-new-cluster"]).await?;
    let started = crate::mariadb::service_control(crate::mariadb::ServiceAction::Start).await;
    let _ = ctx.run("systemctl", &["unset-environment", "MYSQLD_OPTS"]).await;
    started
}

/// Undo a failed attempt so the server is not left stopped with half a cluster config.
async fn roll_back(st: &AppState, ctx: &JobCtx) {
    ctx.log("Rolling back: removing the Galera settings and starting MariaDB normally").await;
    st.mariadb.reset_pool().await;
    let _ = crate::mariadb::service_control(crate::mariadb::ServiceAction::Stop).await;
    let _ = std::fs::remove_file(galera_cnf_path(&st.mariadb));
    let _ = crate::mariadb::service_control(crate::mariadb::ServiceAction::Start).await;
    st.mariadb.reset_pool().await;
}

// ------------------------------------------------------------ first node

/// Turn this server into the first node of a new cluster.
pub async fn bootstrap(st: AppState, ctx: JobCtx, cluster: String, address: String) -> Result<()> {
    let cluster = clean_name(&cluster)?;
    let me = clean_host(&address)?;
    if st.mariadb.server_binary().is_none() {
        bail!("Install MariaDB first");
    }
    ctx.step(5, "Preparing packages").await;
    let provider = prepare_packages(&ctx, &st.os).await?;

    ctx.step(20, "Creating the state-transfer account").await;
    let pool = st.mariadb.pool().await?;
    let sst_password = random_token::<20>();
    let acct = account(SST_USER, "localhost");
    for sql in [
        format!("DROP USER IF EXISTS {acct}"),
        format!("CREATE USER {acct} IDENTIFIED BY {}", literal(&sst_password)),
        format!("GRANT RELOAD, PROCESS, LOCK TABLES, BINLOG MONITOR, CONNECTION ADMIN, REPLICA MONITOR ON *.* TO {acct}"),
    ] {
        sqlx::raw_sql(sqlx::AssertSqlSafe(sql)).execute(&pool).await.context("creating the state-transfer account")?;
    }

    ctx.step(35, "Writing the Galera configuration").await;
    let node_name = hostname();
    write_cnf(&st.mariadb, &render_cnf(&provider, &cluster, &[me.clone()], &me, &node_name, &sst_password))?;
    crate::db::set_setting(&st.db, K_NAME, &cluster).await?;
    crate::db::set_setting(&st.db, K_SST, &st.secrets.encrypt(&sst_password)?).await?;
    crate::db::set_setting(&st.db, K_NODES, &serde_json::to_string(&[&me])?).await?;

    ctx.step(50, "Restarting MariaDB as the first cluster node").await;
    st.mariadb.reset_pool().await;
    let _ = crate::mariadb::service_control(crate::mariadb::ServiceAction::Stop).await;
    let started = async {
        start_new_cluster(&ctx).await.context("starting the new cluster")?;
        wait_synced(&st, &ctx, 1, 120).await
    }
    .await;
    if let Err(e) = started {
        roll_back(&st, &ctx).await;
        return Err(e);
    }
    crate::db::set_setting(&st.db, "cluster.role", "galera").await?;
    ctx.log("Cluster is up. Add more nodes with a pairing token.").await;
    Ok(())
}

fn hostname() -> String {
    sysinfo::System::host_name().unwrap_or_else(|_| "node".into()).chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '-' }).collect()
}

// ------------------------------------------------------------ existing node answers a join request

pub async fn join(st: &AppState, caller: std::net::IpAddr) -> Result<Value> {
    if super::role(st).await != "galera" {
        bail!("This server is not part of a Galera cluster yet. Create the cluster here first.");
    }
    let peer = caller.to_string();
    open_cluster_ports(st, &peer).await?;
    let cluster = crate::db::get_setting(&st.db, K_NAME).await?.ok_or_else(|| anyhow!("cluster name missing"))?;
    let enc = crate::db::get_setting(&st.db, K_SST).await?.ok_or_else(|| anyhow!("state-transfer secret missing"))?;
    let sst = st.secrets.decrypt(&enc)?;
    let mut list = nodes(st).await;
    let existing = list.clone();
    if !list.contains(&peer) {
        list.push(peer.clone());
    }
    crate::db::set_setting(&st.db, K_NODES, &serde_json::to_string(&list)?).await?;
    // Remember the new member for the next restart of this node.
    if let (Ok(path), Some(provider)) = (std::fs::read_to_string(galera_cnf_path(&st.mariadb)), provider_path(&st.os)) {
        let me = path.lines().find_map(|l| l.strip_prefix("wsrep_node_address = ")).unwrap_or("").to_string();
        write_cnf(&st.mariadb, &render_cnf(&provider, &cluster, &list, &me, &hostname(), &sst))?;
    }
    // The panel's own database account is part of the replicated data, so every node must use
    // the same password for it. The joining node adopts this one.
    let admin_password = st.mariadb.admin_credentials().map(|c| c.1).map_err(|e| anyhow!("{e}"))?;
    Ok(json!({ "cluster": cluster, "nodes": existing, "your_address": peer, "sst_password": sst, "admin_password": admin_password }))
}

// ------------------------------------------------------------ joining node

pub async fn join_cluster(st: AppState, ctx: JobCtx, token: Token) -> Result<()> {
    if st.mariadb.server_binary().is_none() {
        bail!("Install MariaDB first");
    }
    ctx.step(5, "Preparing packages").await;
    let provider = prepare_packages(&ctx, &st.os).await?;
    let client = pinned_client(&token.fp, 120)?;

    ctx.step(15, &format!("Contacting the cluster node at {}", token.u)).await;
    let res = client
        .post(format!("{}/api/cluster/node/join", token.u))
        .bearer_auth(&token.s)
        .json(&json!({ "purpose": "galera" }))
        .send()
        .await
        .context("The cluster node is not reachable — check its address and that the panel port is open")?;
    if !res.status().is_success() {
        bail!("The cluster node refused to let this server join: {}", res.text().await.unwrap_or_default().trim());
    }
    let info: Value = res.json().await.context("unexpected answer from the cluster node")?;
    let cluster = clean_name(info["cluster"].as_str().unwrap_or(""))?;
    let me = clean_host(info["your_address"].as_str().unwrap_or(""))?;
    let sst = info["sst_password"].as_str().ok_or_else(|| anyhow!("no state-transfer secret received"))?.to_string();
    let admin_password = info["admin_password"].as_str().ok_or_else(|| anyhow!("no panel account secret received"))?.to_string();
    let mut list: Vec<String> = info["nodes"].as_array().map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect()).unwrap_or_default();
    if list.is_empty() {
        list.push(token.host());
    }
    if !list.contains(&me) {
        list.push(me.clone());
    }
    ctx.log(&format!("Joining cluster '{cluster}' as {me}; existing nodes: {}", list.join(", "))).await;

    ctx.step(25, "Opening the cluster ports for the other nodes").await;
    for peer in list.iter().filter(|p| **p != me) {
        open_cluster_ports(&st, peer).await?;
    }

    ctx.step(35, "Stopping MariaDB and setting the current data aside").await;
    st.mariadb.reset_pool().await;
    let _ = crate::mariadb::service_control(crate::mariadb::ServiceAction::Stop).await;
    let datadir = PathBuf::from("/var/lib/mysql");
    let aside = PathBuf::from(format!("/var/lib/mysql.pre-galera-{}", crate::util::now()));
    if datadir.exists() {
        std::fs::rename(&datadir, &aside).context("moving the data directory aside")?;
        ctx.log(&format!("Previous data kept at {}", aside.display())).await;
    }
    std::fs::create_dir_all(&datadir)?;
    ctx.run("chown", &["mysql:mysql", "/var/lib/mysql"]).await?;
    std::fs::set_permissions(&datadir, std::os::unix::fs::PermissionsExt::from_mode(0o750))?;
    if st.os.family == OsFamily::Rhel {
        let _ = ctx.run("restorecon", &["-R", "/var/lib/mysql"]).await;
    }
    // Replication from an earlier role would conflict with cluster replication.
    let _ = std::fs::remove_file(cluster_cnf_path(&st.mariadb));

    let joined = async {
        ctx.step(45, "Starting MariaDB — the cluster copies its data to this node").await;
        write_cnf(&st.mariadb, &render_cnf(&provider, &cluster, &list, &me, &hostname(), &sst))?;
        crate::mariadb::service_control(crate::mariadb::ServiceAction::Start).await.context("MariaDB did not start. The data transfer log is in journalctl -u mariadb")?;
        wait_synced(&st, &ctx, 2, 600).await?;
        ctx.step(90, "Adopting the cluster's panel database account").await;
        // The copied data already contains the panel's account with the cluster's password.
        // Re-creating it here would change that password on every node.
        st.mariadb.save_admin_secret(&admin_password)?;
        st.mariadb.reset_pool().await;
        st.mariadb.pool().await.map(|_| ()).context("the panel cannot log in to the copied data with the cluster's account")
    }
    .await;
    if let Err(e) = joined {
        // Put the original data back so the server is exactly as it was before.
        ctx.log("Join failed — restoring this server's original data").await;
        st.mariadb.reset_pool().await;
        let _ = crate::mariadb::service_control(crate::mariadb::ServiceAction::Stop).await;
        let _ = std::fs::remove_file(galera_cnf_path(&st.mariadb));
        if aside.exists() {
            let _ = std::fs::remove_dir_all(&datadir);
            let _ = std::fs::rename(&aside, &datadir);
        }
        let _ = crate::mariadb::service_control(crate::mariadb::ServiceAction::Start).await;
        st.mariadb.reset_pool().await;
        return Err(e);
    }
    crate::db::set_setting(&st.db, K_NAME, &cluster).await?;
    crate::db::set_setting(&st.db, K_SST, &st.secrets.encrypt(&sst)?).await?;
    crate::db::set_setting(&st.db, K_NODES, &serde_json::to_string(&list)?).await?;
    crate::db::set_setting(&st.db, "cluster.role", "galera").await?;
    let _ = st.backups.new_epoch().await;
    ctx.log("This node is now part of the cluster.").await;
    Ok(())
}

// ------------------------------------------------------------ status and control

pub async fn status(st: &AppState) -> Result<Value> {
    let role = super::role(st).await;
    let pool = match st.mariadb.pool().await {
        Ok(p) => p,
        Err(e) => return Ok(json!({ "role": role, "error": format!("{e:#}") })),
    };
    let w = wsrep(&pool).await;
    let get = |k: &str| w.get(k).cloned().unwrap_or(Value::Null);
    let on = w.get("wsrep_ready").is_some() && get("wsrep_cluster_size").as_str().is_some_and(|s| s != "0") || get("wsrep_connected").as_str() == Some("ON");
    Ok(json!({
        "role": role,
        "enabled": on && role == "galera",
        "cluster_name": crate::db::get_setting(&st.db, K_NAME).await?,
        "nodes": nodes(st).await,
        "provider_available": provider_path(&st.os).is_some(),
        "wsrep": {
            "ready": get("wsrep_ready"),
            "connected": get("wsrep_connected"),
            "cluster_status": get("wsrep_cluster_status"),
            "cluster_size": get("wsrep_cluster_size"),
            "local_state": get("wsrep_local_state_comment"),
            "incoming_addresses": get("wsrep_incoming_addresses"),
            "conf_id": get("wsrep_cluster_conf_id"),
            "recv_queue": get("wsrep_local_recv_queue"),
            "send_queue": get("wsrep_local_send_queue"),
            "flow_control_paused": get("wsrep_flow_control_paused"),
            "state_uuid": get("wsrep_cluster_state_uuid"),
        },
    }))
}

/// Leave the cluster and run as a normal standalone server with the data this node has.
pub async fn leave(st: AppState, ctx: JobCtx) -> Result<()> {
    ctx.step(20, "Stopping MariaDB").await;
    st.mariadb.reset_pool().await;
    let _ = crate::mariadb::service_control(crate::mariadb::ServiceAction::Stop).await;
    ctx.step(50, "Removing the Galera settings").await;
    let _ = std::fs::remove_file(galera_cnf_path(&st.mariadb));
    ctx.step(70, "Starting MariaDB on its own").await;
    crate::mariadb::service_control(crate::mariadb::ServiceAction::Start).await?;
    st.mariadb.reset_pool().await;
    crate::db::set_setting(&st.db, "cluster.role", "standalone").await?;
    for k in [K_NAME, K_SST, K_NODES] {
        sqlx::query("DELETE FROM settings WHERE key = ?").bind(k).execute(&st.db).await?;
    }
    ctx.log("This server is standalone again. The other nodes keep running and will see it leave.").await;
    Ok(())
}

/// After every node has been down: start this node as a new cluster seed.
pub async fn force_bootstrap(st: AppState, ctx: JobCtx) -> Result<()> {
    if super::role(&st).await != "galera" {
        bail!("This server is not a Galera node");
    }
    ctx.step(20, "Stopping MariaDB").await;
    st.mariadb.reset_pool().await;
    let _ = crate::mariadb::service_control(crate::mariadb::ServiceAction::Stop).await;
    // A node that did not shut down last may refuse to bootstrap until it is marked safe.
    let state = std::path::Path::new("/var/lib/mysql/grastate.dat");
    if let Ok(t) = std::fs::read_to_string(state) {
        if t.contains("safe_to_bootstrap: 0") {
            std::fs::write(state, t.replace("safe_to_bootstrap: 0", "safe_to_bootstrap: 1"))?;
            ctx.log("Marked this node as safe to bootstrap").await;
        }
    }
    ctx.step(50, "Starting a new cluster from this node").await;
    start_new_cluster(&ctx).await?;
    wait_synced(&st, &ctx, 1, 120).await?;
    Ok(())
}
