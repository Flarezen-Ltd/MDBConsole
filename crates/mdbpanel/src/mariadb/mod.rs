//! MariaDB lifecycle: detection, status, systemd control and the panel's own
//! admin connection.

pub mod baseconfig;
pub mod cnf;
pub mod accounts;
pub mod files;
pub mod monitor;
pub mod schema;
pub mod slowlog;
pub mod sqlutil;
pub mod tuning;
pub mod variables;
pub mod install;
pub mod versions;

use crate::config::{set_mode, Config};
use crate::osinfo::OsInfo;
use anyhow::{anyhow, bail, Context, Result};
use serde::Serialize;
use sqlx::mysql::{MySqlConnectOptions, MySqlPool, MySqlPoolOptions};
use sqlx::Row;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::process::Command;
use tokio::sync::Mutex;

pub const SERVICE: &str = "mariadb";
pub const ADMIN_USER: &str = "mdbpanel_admin";
pub const JOB_KIND: &str = "mariadb";
const SERVER_BINARIES: &[&str] = &["/usr/sbin/mariadbd", "/usr/sbin/mysqld", "/usr/libexec/mariadbd"];
const SOCKETS: &[&str] = &["/run/mysqld/mysqld.sock", "/var/lib/mysql/mysql.sock", "/var/run/mysqld/mysqld.sock"];

#[derive(Clone)]
pub struct MariaDb {
    pub os: Arc<OsInfo>,
    secret_path: PathBuf,
    pool: Arc<Mutex<Option<MySqlPool>>>,
    pub versions: versions::VersionCache,
}

impl MariaDb {
    pub fn new(cfg: &Config, os: Arc<OsInfo>) -> Self {
        Self {
            os,
            secret_path: cfg.data_dir.join("mariadb-admin.secret"),
            pool: Default::default(),
            versions: Default::default(),
        }
    }

    pub fn panel_cnf_path(&self) -> PathBuf {
        Path::new(self.os.mariadb_conf_dir()).join(baseconfig::PANEL_CNF_NAME)
    }

    pub fn server_binary(&self) -> Option<&'static str> {
        SERVER_BINARIES.iter().copied().find(|p| Path::new(p).exists())
    }

    pub fn socket_path(&self) -> Option<&'static str> {
        SOCKETS.iter().copied().find(|p| Path::new(p).exists())
    }

    pub fn save_admin_secret(&self, password: &str) -> Result<()> {
        std::fs::write(&self.secret_path, password)?;
        set_mode(&self.secret_path, 0o600);
        Ok(())
    }

    pub fn remove_admin_secret(&self) {
        let _ = std::fs::remove_file(&self.secret_path);
    }

    /// (user, password, socket) for tools like mariadb-backup / mariadb-dump.
    pub fn admin_credentials(&self) -> anyhow::Result<(String, String, String)> {
        let pw = self.admin_secret().ok_or_else(|| anyhow!("Panel admin credentials missing — MariaDB was not installed by the panel"))?;
        let sock = self.socket_path().ok_or_else(|| anyhow!("MariaDB socket not found — is the server running?"))?;
        Ok((ADMIN_USER.to_string(), pw, sock.to_string()))
    }

    fn admin_secret(&self) -> Option<String> {
        std::fs::read_to_string(&self.secret_path).ok().map(|s| s.trim().to_string())
    }

    /// Drop the cached pool (after restarts / uninstall).
    pub async fn reset_pool(&self) {
        if let Some(p) = self.pool.lock().await.take() {
            p.close().await;
        }
    }

    /// Pool connected as the panel admin user over the unix socket.
    pub async fn pool(&self) -> Result<MySqlPool> {
        let mut guard = self.pool.lock().await;
        if let Some(p) = guard.as_ref() {
            if !p.is_closed() {
                return Ok(p.clone());
            }
        }
        let socket = self.socket_path().ok_or_else(|| anyhow!("MariaDB socket not found — is the server running?"))?;
        let password = self.admin_secret().ok_or_else(|| anyhow!("Panel admin credentials missing — MariaDB was not installed by the panel"))?;
        let opts = MySqlConnectOptions::new()
            .socket(socket)
            .username(ADMIN_USER)
            .password(&password);
        let pool = MySqlPoolOptions::new()
            .max_connections(4)
            .acquire_timeout(Duration::from_secs(5))
            .idle_timeout(Duration::from_secs(300))
            .connect_with(opts)
            .await
            .context("connecting to MariaDB")?;
        *guard = Some(pool.clone());
        Ok(pool)
    }

    pub async fn status(&self) -> MariaDbStatus {
        let binary = self.server_binary();
        let version = match binary {
            Some(b) => cmd_output(b, &["--version"]).await.ok().map(|v| parse_version(&v)),
            None => None,
        };
        let svc = service_info().await;
        let mut server = None;
        let mut sql_error = None;
        if binary.is_some() && svc.active_state == "active" {
            match self.server_stats().await {
                Ok(s) => server = Some(s),
                Err(e) => {
                    self.reset_pool().await;
                    sql_error = Some(format!("{e:#}"));
                }
            }
        }
        MariaDbStatus {
            installed: binary.is_some(),
            version,
            managed: self.panel_cnf_path().exists(),
            galera_installed: Path::new(baseconfig::galera_provider(&self.os)).exists(),
            config_path: self.panel_cnf_path().display().to_string(),
            service: svc,
            server,
            sql_error,
        }
    }

    async fn server_stats(&self) -> Result<ServerStats> {
        let pool = self.pool().await?;
        let vars = sqlx::query(
            "SELECT VARIABLE_NAME, VARIABLE_VALUE FROM information_schema.GLOBAL_VARIABLES WHERE VARIABLE_NAME IN
             ('VERSION','VERSION_COMMENT','DATADIR','PORT','BIND_ADDRESS','SOCKET','SERVER_ID','LOG_BIN','GTID_CURRENT_POS',
              'WSREP_ON','WSREP_CLUSTER_NAME','WSREP_NODE_NAME','INNODB_BUFFER_POOL_SIZE','MAX_CONNECTIONS','CHARACTER_SET_SERVER','COLLATION_SERVER')",
        )
        .fetch_all(&pool)
        .await?;
        let status = sqlx::query(
            "SELECT VARIABLE_NAME, VARIABLE_VALUE FROM information_schema.GLOBAL_STATUS WHERE VARIABLE_NAME IN
             ('UPTIME','THREADS_CONNECTED','THREADS_RUNNING','QUESTIONS','MAX_USED_CONNECTIONS','SLOW_QUERIES')",
        )
        .fetch_all(&pool)
        .await?;
        let get = |rows: &[sqlx::mysql::MySqlRow], k: &str| -> String {
            rows.iter()
                .find(|r| r.try_get::<String, _>(0).map(|n| n.eq_ignore_ascii_case(k)).unwrap_or(false))
                .and_then(|r| r.try_get::<String, _>(1).ok())
                .unwrap_or_default()
        };
        let num = |rows: &[sqlx::mysql::MySqlRow], k: &str| get(rows, k).parse::<u64>().unwrap_or(0);
        let db_count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM information_schema.SCHEMATA WHERE SCHEMA_NAME NOT IN ('mysql','information_schema','performance_schema','sys')",
        )
        .fetch_one(&pool)
        .await?;
        let data_size: u64 = sqlx::query_scalar(
            "SELECT CAST(COALESCE(SUM(DATA_LENGTH + INDEX_LENGTH), 0) AS UNSIGNED) FROM information_schema.TABLES",
        )
        .fetch_one(&pool)
        .await?;
        Ok(ServerStats {
            version: get(&vars, "VERSION"),
            version_comment: get(&vars, "VERSION_COMMENT"),
            datadir: get(&vars, "DATADIR"),
            port: num(&vars, "PORT") as u16,
            bind_address: get(&vars, "BIND_ADDRESS"),
            socket: get(&vars, "SOCKET"),
            server_id: num(&vars, "SERVER_ID"),
            log_bin: get(&vars, "LOG_BIN") == "ON",
            gtid_current_pos: get(&vars, "GTID_CURRENT_POS"),
            wsrep_on: get(&vars, "WSREP_ON") == "ON",
            wsrep_cluster_name: get(&vars, "WSREP_CLUSTER_NAME"),
            wsrep_node_name: get(&vars, "WSREP_NODE_NAME"),
            buffer_pool_size: num(&vars, "INNODB_BUFFER_POOL_SIZE"),
            max_connections: num(&vars, "MAX_CONNECTIONS"),
            charset: get(&vars, "CHARACTER_SET_SERVER"),
            collation: get(&vars, "COLLATION_SERVER"),
            uptime: num(&status, "UPTIME"),
            threads_connected: num(&status, "THREADS_CONNECTED"),
            threads_running: num(&status, "THREADS_RUNNING"),
            questions: num(&status, "QUESTIONS"),
            max_used_connections: num(&status, "MAX_USED_CONNECTIONS"),
            slow_queries: num(&status, "SLOW_QUERIES"),
            databases: db_count as u64,
            data_size,
        })
    }
}

#[derive(Debug, Serialize)]
pub struct MariaDbStatus {
    pub installed: bool,
    pub version: Option<String>,
    /// Panel-managed config present (installed through the panel).
    pub managed: bool,
    pub galera_installed: bool,
    pub config_path: String,
    pub service: ServiceInfo,
    pub server: Option<ServerStats>,
    pub sql_error: Option<String>,
}

#[derive(Debug, Serialize, Default)]
pub struct ServiceInfo {
    pub active_state: String,
    pub sub_state: String,
    pub enabled: String,
    pub main_pid: u32,
    pub memory_bytes: Option<u64>,
}

#[derive(Debug, Serialize)]
pub struct ServerStats {
    pub version: String,
    pub version_comment: String,
    pub datadir: String,
    pub port: u16,
    pub bind_address: String,
    pub socket: String,
    pub server_id: u64,
    pub log_bin: bool,
    pub gtid_current_pos: String,
    pub wsrep_on: bool,
    pub wsrep_cluster_name: String,
    pub wsrep_node_name: String,
    pub buffer_pool_size: u64,
    pub max_connections: u64,
    pub charset: String,
    pub collation: String,
    pub uptime: u64,
    pub threads_connected: u64,
    pub threads_running: u64,
    pub questions: u64,
    pub max_used_connections: u64,
    pub slow_queries: u64,
    pub databases: u64,
    pub data_size: u64,
}

/// "mariadbd  Ver 11.8.10-MariaDB-ubu2404 for debian-linux-gnu on x86_64 (...)" -> "11.8.10"
pub fn parse_version(out: &str) -> String {
    out.split_whitespace()
        .skip_while(|w| *w != "Ver")
        .nth(1)
        .map(|v| v.split('-').next().unwrap_or(v).to_string())
        .unwrap_or_else(|| out.trim().to_string())
}

pub async fn cmd_output(program: &str, args: &[&str]) -> Result<String> {
    let out = Command::new(program).args(args).output().await.with_context(|| format!("running {program}"))?;
    if !out.status.success() {
        bail!(
            "{program} failed: {}",
            String::from_utf8_lossy(&out.stderr).trim().lines().last().unwrap_or("")
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

pub async fn service_info() -> ServiceInfo {
    let Ok(out) = cmd_output(
        "systemctl",
        &["show", SERVICE, "--property=ActiveState,SubState,UnitFileState,MainPID,MemoryCurrent"],
    )
    .await
    else {
        return ServiceInfo { active_state: "unknown".into(), ..Default::default() };
    };
    let mut info = ServiceInfo::default();
    for line in out.lines() {
        let Some((k, v)) = line.split_once('=') else { continue };
        match k {
            "ActiveState" => info.active_state = v.into(),
            "SubState" => info.sub_state = v.into(),
            "UnitFileState" => info.enabled = v.into(),
            "MainPID" => info.main_pid = v.parse().unwrap_or(0),
            "MemoryCurrent" => info.memory_bytes = v.parse().ok(),
            _ => {}
        }
    }
    info
}

#[derive(Debug, Clone, Copy, serde::Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ServiceAction {
    Start,
    Stop,
    Restart,
}

impl ServiceAction {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::Stop => "stop",
            Self::Restart => "restart",
        }
    }
}

pub async fn service_control(action: ServiceAction) -> Result<()> {
    let out = Command::new("systemctl").args([action.as_str(), SERVICE]).output().await?;
    if !out.status.success() {
        let raw = cmd_output("journalctl", &["-u", SERVICE, "-n", "60", "--no-pager", "-o", "cat"])
            .await
            .unwrap_or_default();
        // Prefer the actual error lines over start-up notes.
        let errors: Vec<&str> = raw.lines().filter(|l| l.contains("[ERROR]")).collect();
        let journal = if errors.is_empty() {
            raw.lines().rev().take(12).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join("\n")
        } else {
            errors.iter().rev().take(8).rev().copied().collect::<Vec<_>>().join("\n")
        };
        bail!(
            "systemctl {} {} failed: {}\n{}",
            action.as_str(),
            SERVICE,
            String::from_utf8_lossy(&out.stderr).trim(),
            journal.trim()
        );
    }
    Ok(())
}

pub async fn journal(lines: u32) -> Result<String> {
    let n = lines.clamp(10, 2000).to_string();
    cmd_output("journalctl", &["-u", SERVICE, "-n", &n, "--no-pager", "-o", "short-iso"]).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_version_string() {
        assert_eq!(
            parse_version("/usr/sbin/mariadbd  Ver 11.8.10-MariaDB-ubu2404 for debian-linux-gnu on x86_64 (mariadb.org binary distribution)\n"),
            "11.8.10"
        );
        assert_eq!(parse_version("mysqld  Ver 10.11.6-MariaDB for Linux on x86_64"), "10.11.6");
    }
}
