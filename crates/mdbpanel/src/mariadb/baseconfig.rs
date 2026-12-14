//! The panel-managed MariaDB config (`90-mdbpanel.cnf`).
//!
//! Binlog + GTID are always on (needed for incremental backups and future
//! replication). Galera identity is written but `wsrep_on=OFF` until a second
//! node joins.

use crate::osinfo::{OsFamily, OsInfo};

pub const PANEL_CNF_NAME: &str = "90-mdbpanel.cnf";

pub struct BaseConfigInput<'a> {
    pub server_id: u32,
    pub hostname: &'a str,
    pub total_mem_bytes: u64,
}

/// ~50% of RAM on hosts with >= 2 GiB (25% otherwise), in 128 MiB steps.
pub fn buffer_pool_mb(total_mem_bytes: u64) -> u64 {
    let mb = total_mem_bytes / 1024 / 1024;
    let target = if mb >= 2048 { mb / 2 } else { mb / 4 };
    ((target / 128).max(1)) * 128
}

pub fn galera_provider(os: &OsInfo) -> &'static str {
    match os.family {
        OsFamily::Rhel => "/usr/lib64/galera-4/libgalera_smm.so",
        _ => "/usr/lib/galera/libgalera_smm.so",
    }
}

fn sanitize_name(s: &str) -> String {
    let out: String = s
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.' { c } else { '-' })
        .collect();
    if out.is_empty() { "node1".into() } else { out }
}

pub fn render(input: &BaseConfigInput) -> String {
    let pool = buffer_pool_mb(input.total_mem_bytes);
    let node = sanitize_name(input.hostname);
    format!(
        r#"# Managed by mdbpanel — edit through the panel. Manual edits may be overwritten.

[mariadbd]
# --- Identity & networking -------------------------------------------------
server_id                  = {server_id}
bind_address               = 0.0.0.0
port                       = 3306
max_connections            = 200
skip_name_resolve          = ON

# --- Character set ---------------------------------------------------------
character_set_server       = utf8mb4
collation_server           = utf8mb4_unicode_ci

# --- InnoDB ----------------------------------------------------------------
default_storage_engine     = InnoDB
innodb_buffer_pool_size    = {pool}M
innodb_log_file_size       = 256M
innodb_flush_log_at_trx_commit = 1
innodb_file_per_table      = ON
innodb_autoinc_lock_mode   = 2

# --- Binary log & GTID (incremental backups / replication) -----------------
log_bin                    = mariadb-bin
log_bin_index              = mariadb-bin.index
binlog_format              = ROW
binlog_expire_logs_seconds = 604800
max_binlog_size            = 256M
sync_binlog                = 1
log_slave_updates          = ON
gtid_strict_mode           = ON
gtid_domain_id             = 0

# --- Slow query log --------------------------------------------------------
slow_query_log             = ON
slow_query_log_file        = mariadb-slow.log
long_query_time            = 2

[galera]
# Galera-ready: identity is set, replication is off until a second node joins.
wsrep_on                   = OFF
wsrep_cluster_name         = mdbpanel-cluster
wsrep_node_name            = {node}
"#,
        server_id = input.server_id,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buffer_pool_sizing() {
        assert_eq!(buffer_pool_mb(4 * 1024 * 1024 * 1024), 2048);
        assert_eq!(buffer_pool_mb(3_800 * 1024 * 1024), 1792);
        assert_eq!(buffer_pool_mb(1024 * 1024 * 1024), 256);
        assert_eq!(buffer_pool_mb(256 * 1024 * 1024), 128);
    }

    #[test]
    fn renders_identity() {
        let cnf = render(&BaseConfigInput { server_id: 42, hostname: "db 1!", total_mem_bytes: 4 << 30 });
        assert!(cnf.contains("server_id                  = 42"));
        assert!(cnf.contains("wsrep_node_name            = db-1-"));
        assert!(cnf.contains("wsrep_on                   = OFF"));
        assert!(cnf.contains("innodb_buffer_pool_size    = 2048M"));
    }
}
