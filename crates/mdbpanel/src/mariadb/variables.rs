//! System variables: metadata, typed validation and applying changes.

use super::{files, MariaDb};
use anyhow::{anyhow, bail, Result};
use serde::{Deserialize, Serialize};
use sqlx::{Row, SqlitePool};
use std::collections::HashMap;

#[derive(Debug, Clone, Serialize)]
pub struct VarInfo {
    pub name: String,
    pub value: Option<String>,
    pub default: Option<String>,
    /// COMPILE-TIME | CONFIG | SQL | AUTO | ...
    pub origin: String,
    /// GLOBAL | SESSION (global+session) | SESSION ONLY
    pub scope: String,
    pub vtype: String,
    pub comment: String,
    pub min: Option<String>,
    pub max: Option<String>,
    pub block_size: Option<String>,
    pub options: Option<Vec<String>>,
    /// Can be changed at runtime with SET GLOBAL.
    pub dynamic: bool,
    /// Can be changed at all (runtime or via config + restart).
    pub editable: bool,
    pub source_path: Option<String>,
    pub category: &'static str,
    /// Value saved to config that takes effect after a restart.
    pub pending: Option<String>,
}

pub fn category(name: &str) -> &'static str {
    let n = name;
    let starts = |ps: &[&str]| ps.iter().any(|p| n.starts_with(p));
    const RULES: &[(&str, &[&str])] = &[
        ("Galera", &["wsrep"]),
        ("InnoDB", &["innodb", "ignore_builtin_innodb"]),
        ("Aria", &["aria"]),
        ("MyISAM", &["myisam", "key_buffer", "key_cache", "concurrent_insert", "delay_key_write", "bulk_insert_buffer", "preload_buffer", "delayed_", "max_delayed", "max_insert_delayed", "low_priority_updates", "max_write_lock_count", "skip_external_locking"]),
        ("Replication & binlog", &["binlog", "log_bin", "sync_binlog", "expire_logs", "max_binlog", "gtid", "last_gtid", "log_slave", "slave", "replicate", "relay", "rpl", "master", "read_only", "server_id", "log_replica", "replica", "sync_master", "sync_relay", "max_relay", "report_", "init_slave", "pseudo_slave", "skip_parallel_replication", "skip_replication", "show_slave", "sql_slave", "default_master", "read_binlog", "sql_log_bin", "encrypt_binlog", "create_tmp_table_binlog"]),
        ("Performance schema", &["performance_schema", "profiling", "userstat", "max_digest_length"]),
        ("Query cache", &["query_cache", "have_query_cache"]),
        ("Logging", &["slow_", "long_query", "log_", "general_log", "note_verbosity", "sql_log_off", "sql_notes", "sql_warnings", "max_error_count", "core_file"]),
        ("Connections & network", &["max_connections", "max_user_connections", "max_connect_errors", "thread", "connect_timeout", "wait_timeout", "interactive_timeout", "idle_", "net_", "max_allowed_packet", "back_log", "bind_address", "port", "skip_networking", "socket", "skip_name_resolve", "extra_port", "extra_max_connections", "proxy_protocol", "tcp_", "host_cache", "hostname", "redirect_url", "init_connect", "protocol_version", "session_track", "max_session_mem", "max_statement_time"]),
        ("Character sets & time", &["character_set", "collation", "lc_", "default_week_format", "time_zone", "system_time_zone", "div_precision", "default_regex"]),
        ("Security", &["ssl", "tls", "require_secure", "secure_", "strict_password", "password", "old_passwords", "max_password", "default_password", "disconnect_on_expired", "have_ssl", "have_openssl", "have_crypt", "block_encryption", "encrypt_", "local_infile", "allow_suspicious", "automatic_sp", "skip_grant", "skip_show_database", "external_user", "proxy_user"]),
        ("Query execution", &["optimizer", "join_", "sort_", "tmp_", "max_heap", "read_buffer", "read_rnd", "eq_range", "in_predicate", "max_sort", "max_length_for_sort", "range_alloc", "histogram", "use_stat_tables", "big_tables", "max_tmp", "analyze_", "expensive_subquery", "max_join_size", "max_seeks", "min_examined", "mrr_buffer", "rowid_", "max_rowid", "query_alloc", "query_prealloc", "group_concat", "max_recursive", "max_sp_recursion", "stored_program", "max_prepared", "max_open_cursors", "sql_big_selects", "sql_buffer_result", "sql_select_limit", "sql_safe_updates", "mhnsw", "ft_"]),
        ("Tables & storage", &["table_", "open_files", "lower_case", "default_storage", "default_tmp_storage", "enforce_storage", "storage_engine", "datadir", "basedir", "tmpdir", "plugin_", "pid_file", "path", "large_", "locked_in_memory", "column_compression", "flush", "sync_frm", "keep_files", "ignore_db_dirs", "metadata_locks", "have_"]),
        ("Transactions & SQL", &["sql_mode", "autocommit", "transaction", "tx_", "lock_wait", "deadlock", "completion_type", "auto_increment", "explicit_defaults", "foreign_key", "unique_checks", "check_constraint", "alter_algorithm", "system_versioning", "standard_compliant", "updatable_views", "sql_", "old_mode", "new_mode", "old", "mysql56_temporal", "event_scheduler", "init_file"]),
    ];
    RULES.iter().find(|(_, ps)| starts(ps)).map(|(c, _)| *c).unwrap_or("Server info")
}

/// Pending (restart-required) values: name -> (value, saved_at)
type Pending = HashMap<String, (String, i64)>;
const PENDING_KEY: &str = "config.pending_restart";

async fn load_pending(db: &SqlitePool) -> Pending {
    crate::db::get_setting(db, PENDING_KEY)
        .await
        .ok()
        .flatten()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

async fn save_pending(db: &SqlitePool, p: &Pending) -> Result<()> {
    crate::db::set_setting(db, PENDING_KEY, &serde_json::to_string(p)?).await
}

/// Drop pending entries saved before the server's last start.
async fn live_pending(db: &SqlitePool, mdb: &MariaDb) -> Pending {
    let mut p = load_pending(db).await;
    if p.is_empty() {
        return p;
    }
    if let Ok(pool) = mdb.pool().await {
        if let Ok(uptime) = sqlx::query("SHOW GLOBAL STATUS LIKE 'Uptime'")
            .fetch_one(&pool)
            .await
            .and_then(|r| r.try_get::<String, _>(1))
        {
            let started = crate::util::now() - uptime.parse::<i64>().unwrap_or(0);
            let before = p.len();
            p.retain(|_, (_, ts)| *ts > started);
            if p.len() != before {
                let _ = save_pending(db, &p).await;
            }
        }
    }
    p
}

pub async fn pending_names(db: &SqlitePool, mdb: &MariaDb) -> Vec<String> {
    let mut v: Vec<String> = live_pending(db, mdb).await.into_keys().collect();
    v.sort();
    v
}

pub async fn list(db: &SqlitePool, mdb: &MariaDb) -> Result<Vec<VarInfo>> {
    let pool = mdb.pool().await?;
    let rows = sqlx::query(
        "SELECT LOWER(VARIABLE_NAME) AS name, GLOBAL_VALUE, DEFAULT_VALUE, GLOBAL_VALUE_ORIGIN, VARIABLE_SCOPE, VARIABLE_TYPE,
                VARIABLE_COMMENT, NUMERIC_MIN_VALUE, NUMERIC_MAX_VALUE, NUMERIC_BLOCK_SIZE, ENUM_VALUE_LIST, READ_ONLY,
                COMMAND_LINE_ARGUMENT, GLOBAL_VALUE_PATH
         FROM information_schema.SYSTEM_VARIABLES ORDER BY VARIABLE_NAME",
    )
    .fetch_all(&pool)
    .await?;
    let pending = live_pending(db, mdb).await;
    let s = |r: &sqlx::mysql::MySqlRow, c: &str| r.try_get::<Option<String>, _>(c).ok().flatten();
    Ok(rows
        .iter()
        .map(|r| {
            let name = s(r, "name").unwrap_or_default();
            let scope = s(r, "VARIABLE_SCOPE").unwrap_or_default();
            let read_only = s(r, "READ_ONLY").as_deref() == Some("YES");
            let cmdline = s(r, "COMMAND_LINE_ARGUMENT");
            let session_only = scope == "SESSION ONLY";
            let dynamic = !read_only && !session_only;
            let settable_in_cnf = !session_only && cmdline.is_some();
            VarInfo {
                category: category(&name),
                pending: pending.get(&name).map(|(v, _)| v.clone()),
                value: s(r, "GLOBAL_VALUE"),
                default: s(r, "DEFAULT_VALUE"),
                origin: s(r, "GLOBAL_VALUE_ORIGIN").unwrap_or_default(),
                vtype: s(r, "VARIABLE_TYPE").unwrap_or_default(),
                comment: s(r, "VARIABLE_COMMENT").unwrap_or_default(),
                min: s(r, "NUMERIC_MIN_VALUE"),
                max: s(r, "NUMERIC_MAX_VALUE"),
                block_size: s(r, "NUMERIC_BLOCK_SIZE"),
                options: s(r, "ENUM_VALUE_LIST").map(|l| l.split(',').map(str::to_string).collect()),
                dynamic,
                editable: dynamic || settable_in_cnf,
                source_path: s(r, "GLOBAL_VALUE_PATH"),
                scope,
                name,
            }
        })
        .collect())
}

// ------------------------------------------------------------------ validation

#[derive(Debug, Clone, PartialEq)]
pub enum SqlValue {
    Str(String),
    Int(i128),
    Float(f64),
}

/// "512M" -> 536870912. Accepts K, M, G, T, P, E (powers of 1024).
pub fn parse_size(s: &str) -> Option<i128> {
    let t = s.trim();
    if t.is_empty() {
        return None;
    }
    let (num, mult) = match t.chars().last()?.to_ascii_uppercase() {
        'K' => (&t[..t.len() - 1], 1i128 << 10),
        'M' => (&t[..t.len() - 1], 1i128 << 20),
        'G' => (&t[..t.len() - 1], 1i128 << 30),
        'T' => (&t[..t.len() - 1], 1i128 << 40),
        'P' => (&t[..t.len() - 1], 1i128 << 50),
        'E' => (&t[..t.len() - 1], 1i128 << 60),
        _ => (t, 1),
    };
    num.trim().parse::<i128>().ok().map(|n| n * mult)
}

/// Validate `input` for variable `v`; returns the value for SET GLOBAL and its
/// option-file representation.
pub fn validate(v: &VarInfo, input: &str) -> Result<(SqlValue, String)> {
    let raw = input.trim();
    if raw.len() > 4096 || raw.contains('\n') || raw.contains('\r') {
        bail!("value is too long or contains line breaks");
    }
    let t = v.vtype.as_str();
    match t {
        "BOOLEAN" => match raw.to_ascii_lowercase().as_str() {
            "on" | "1" | "true" | "yes" => Ok((SqlValue::Str("ON".into()), "ON".into())),
            "off" | "0" | "false" | "no" => Ok((SqlValue::Str("OFF".into()), "OFF".into())),
            _ => bail!("expected ON or OFF"),
        },
        _ if t.contains("INT") => {
            let n = parse_size(raw).ok_or_else(|| anyhow!("expected a whole number (K/M/G suffixes allowed)"))?;
            if let Some(min) = v.min.as_deref().and_then(|m| m.parse::<i128>().ok()) {
                if n < min {
                    bail!("must be at least {min}");
                }
            }
            if let Some(max) = v.max.as_deref().and_then(|m| m.parse::<i128>().ok()) {
                if n > max {
                    bail!("must be at most {max}");
                }
            }
            if t.contains("UNSIGNED") && n < 0 {
                bail!("must not be negative");
            }
            Ok((SqlValue::Int(n), raw.to_string()))
        }
        "DOUBLE" => {
            let f: f64 = raw.parse().map_err(|_| anyhow!("expected a number"))?;
            if !f.is_finite() {
                bail!("expected a finite number");
            }
            if let Some(min) = v.min.as_deref().and_then(|m| m.parse::<f64>().ok()) {
                if f < min {
                    bail!("must be at least {min}");
                }
            }
            if let Some(max) = v.max.as_deref().and_then(|m| m.parse::<f64>().ok()) {
                if f > max {
                    bail!("must be at most {max}");
                }
            }
            Ok((SqlValue::Float(f), raw.to_string()))
        }
        "ENUM" => {
            let opts = v.options.as_deref().unwrap_or_default();
            let hit = opts
                .iter()
                .find(|o| o.eq_ignore_ascii_case(raw))
                .ok_or_else(|| anyhow!("must be one of: {}", opts.join(", ")))?;
            Ok((SqlValue::Str(hit.clone()), hit.clone()))
        }
        "SET" => {
            let opts = v.options.as_deref().unwrap_or_default();
            let mut out = Vec::new();
            for part in raw.split(',').map(str::trim).filter(|p| !p.is_empty()) {
                let hit = opts
                    .iter()
                    .find(|o| o.eq_ignore_ascii_case(part))
                    .ok_or_else(|| anyhow!("'{part}' is not a valid option"))?;
                out.push(hit.clone());
            }
            let joined = out.join(",");
            Ok((SqlValue::Str(joined.clone()), joined))
        }
        _ => Ok((SqlValue::Str(raw.to_string()), raw.to_string())),
    }
}

/// Quote option-file values that would otherwise be mis-parsed.
pub fn cnf_value(v: &str) -> String {
    if v.is_empty() || v.contains(|c: char| c.is_whitespace() || c == '#' || c == ';' || c == '"' || c == '\'') {
        format!("\"{}\"", v.replace('\\', "\\\\").replace('"', "\\\""))
    } else {
        v.to_string()
    }
}

// ------------------------------------------------------------------ apply

#[derive(Debug, Deserialize)]
pub struct Change {
    pub name: String,
    pub value: String,
}

#[derive(Debug, Serialize)]
pub struct ChangeResult {
    pub name: String,
    pub ok: bool,
    pub applied_live: bool,
    pub restart_required: bool,
    pub persisted: bool,
    pub error: Option<String>,
}

pub async fn apply(db: &SqlitePool, mdb: &MariaDb, user_id: Option<i64>, changes: &[Change], persist: bool) -> Result<Vec<ChangeResult>> {
    if changes.is_empty() || changes.len() > 200 {
        bail!("between 1 and 200 changes are allowed");
    }
    let vars: HashMap<String, VarInfo> = list(db, mdb).await?.into_iter().map(|v| (v.name.clone(), v)).collect();
    let pool = mdb.pool().await?;
    let mut results = Vec::new();
    let mut cnf_updates: Vec<(String, String)> = Vec::new();
    let mut pending = load_pending(db).await;

    for c in changes {
        let name = c.name.trim().to_ascii_lowercase();
        let mut res = ChangeResult { name: name.clone(), ok: false, applied_live: false, restart_required: false, persisted: false, error: None };
        let Some(v) = vars.get(&name) else {
            res.error = Some("unknown variable".into());
            results.push(res);
            continue;
        };
        if !v.editable {
            res.error = Some("this variable cannot be changed".into());
            results.push(res);
            continue;
        }
        let (sql_val, cnf_val) = match validate(v, &c.value) {
            Ok(x) => x,
            Err(e) => {
                res.error = Some(e.to_string());
                results.push(res);
                continue;
            }
        };
        if v.dynamic {
            // `name` is a known variable name from SYSTEM_VARIABLES, so it is safe to format.
            let sql = format!("SET GLOBAL `{name}` = ?");
            let q = sqlx::query(sqlx::AssertSqlSafe(sql));
            let q = match &sql_val {
                SqlValue::Str(s) => q.bind(s.clone()),
                SqlValue::Int(n) => match i64::try_from(*n) {
                    Ok(i) => q.bind(i),
                    Err(_) => q.bind(*n as u64),
                },
                SqlValue::Float(f) => q.bind(*f),
            };
            if let Err(e) = q.execute(&pool).await {
                res.error = Some(db_error(&e));
                results.push(res);
                continue;
            }
            res.applied_live = true;
        } else {
            res.restart_required = true;
        }
        if persist || !v.dynamic {
            cnf_updates.push((name.clone(), cnf_value(&cnf_val)));
        }
        res.ok = true;
        results.push(res);
    }

    if !cnf_updates.is_empty() {
        let path = mdb.panel_cnf_path();
        let before = std::fs::read_to_string(&path).unwrap_or_default();
        let mut after = before.clone();
        for (k, v) in &cnf_updates {
            let section = super::cnf::section_of(&after, k).unwrap_or_else(|| "mariadbd".into());
            after = super::cnf::set_option(&after, &section, k, v);
        }
        let note = format!("Set {}", cnf_updates.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join(", "));
        match files::write_validated(db, mdb, user_id, &path, &after, &note).await {
            Ok(()) => {
                let now = crate::util::now();
                for r in results.iter_mut().filter(|r| r.ok && cnf_updates.iter().any(|(k, _)| *k == r.name)) {
                    r.persisted = true;
                    if r.restart_required {
                        let val = cnf_updates.iter().find(|(k, _)| *k == r.name).map(|(_, v)| v.clone()).unwrap_or_default();
                        pending.insert(r.name.clone(), (val, now));
                    }
                }
                save_pending(db, &pending).await?;
            }
            Err(e) => {
                for r in results.iter_mut().filter(|r| r.ok && cnf_updates.iter().any(|(k, _)| *k == r.name)) {
                    if r.restart_required {
                        r.ok = false;
                    }
                    r.error = Some(format!("not saved to config: {e:#}"));
                }
            }
        }
    }
    Ok(results)
}

fn db_error(e: &sqlx::Error) -> String {
    match e {
        sqlx::Error::Database(d) => d.message().to_string(),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn var(vtype: &str, min: Option<&str>, max: Option<&str>, options: Option<&[&str]>) -> VarInfo {
        VarInfo {
            name: "x".into(),
            value: None,
            default: None,
            origin: String::new(),
            scope: "GLOBAL".into(),
            vtype: vtype.into(),
            comment: String::new(),
            min: min.map(Into::into),
            max: max.map(Into::into),
            block_size: None,
            options: options.map(|o| o.iter().map(|s| s.to_string()).collect()),
            dynamic: true,
            editable: true,
            source_path: None,
            category: "General",
            pending: None,
        }
    }

    #[test]
    fn sizes() {
        assert_eq!(parse_size("512M"), Some(512 << 20));
        assert_eq!(parse_size("2g"), Some(2 << 30));
        assert_eq!(parse_size("1024"), Some(1024));
        assert_eq!(parse_size("banana"), None);
    }

    #[test]
    fn validates_types() {
        let b = var("BOOLEAN", None, None, None);
        assert_eq!(validate(&b, "1").unwrap().1, "ON");
        assert!(validate(&b, "maybe").is_err());

        let i = var("BIGINT UNSIGNED", Some("1"), Some("100000"), None);
        assert_eq!(validate(&i, "64K").unwrap().0, SqlValue::Int(65536));
        assert!(validate(&i, "0").is_err());
        assert!(validate(&i, "1M").is_err());

        let e = var("ENUM", None, None, Some(&["MIXED", "STATEMENT", "ROW"]));
        assert_eq!(validate(&e, "row").unwrap().1, "ROW");
        assert!(validate(&e, "fast").is_err());

        let s = var("SET", None, None, Some(&["STRICT_TRANS_TABLES", "NO_ZERO_DATE"]));
        assert_eq!(validate(&s, "strict_trans_tables, no_zero_date").unwrap().1, "STRICT_TRANS_TABLES,NO_ZERO_DATE");
        assert!(validate(&s, "BOGUS").is_err());

        let d = var("DOUBLE", Some("0"), Some("10"), None);
        assert!(validate(&d, "11").is_err());
        assert!(validate(&var("VARCHAR", None, None, None), "a\nb").is_err());
    }

    #[test]
    fn quotes_cnf_values() {
        assert_eq!(cnf_value("ROW"), "ROW");
        assert_eq!(cnf_value("a b"), "\"a b\"");
        assert_eq!(cnf_value(""), "\"\"");
    }

    #[test]
    fn categories() {
        assert_eq!(category("innodb_buffer_pool_size"), "InnoDB");
        assert_eq!(category("wsrep_on"), "Galera");
        assert_eq!(category("max_connections"), "Connections & network");
        assert_eq!(category("binlog_format"), "Replication & binlog");
    }
}
