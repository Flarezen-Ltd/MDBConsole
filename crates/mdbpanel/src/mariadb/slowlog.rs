//! Slow query log: settings, parsing and fingerprint aggregation.

use super::MariaDb;
use anyhow::{bail, Result};
use regex::Regex;
use serde::{Deserialize, Serialize};
use sqlx::Row;
use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

/// Only the tail of the file is analysed.
const MAX_READ: u64 = 16 * 1024 * 1024;

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct SlowSettings {
    pub enabled: bool,
    pub long_query_time: f64,
    pub log_queries_not_using_indexes: bool,
    #[serde(default)]
    pub file: String,
    #[serde(default)]
    pub file_size: u64,
}

pub async fn log_path(mdb: &MariaDb) -> Result<PathBuf> {
    let pool = mdb.pool().await?;
    let row = sqlx::query("SELECT @@slow_query_log_file, @@datadir").fetch_one(&pool).await?;
    let file: String = row.try_get(0)?;
    let datadir: String = row.try_get(1)?;
    let p = PathBuf::from(&file);
    Ok(if p.is_absolute() { p } else { Path::new(&datadir).join(p) })
}

pub async fn settings(mdb: &MariaDb) -> Result<SlowSettings> {
    let pool = mdb.pool().await?;
    let row = sqlx::query("SELECT @@GLOBAL.slow_query_log, @@GLOBAL.long_query_time, @@GLOBAL.log_queries_not_using_indexes")
        .fetch_one(&pool)
        .await?;
    let path = log_path(mdb).await?;
    Ok(SlowSettings {
        enabled: row.try_get::<i64, _>(0).unwrap_or(0) == 1,
        long_query_time: row.try_get::<f64, _>(1).unwrap_or(10.0),
        log_queries_not_using_indexes: row.try_get::<i64, _>(2).unwrap_or(0) == 1,
        file_size: std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0),
        file: path.display().to_string(),
    })
}

/// Apply live with SET GLOBAL and persist into the panel config.
pub async fn update(db: &sqlx::SqlitePool, mdb: &MariaDb, user_id: Option<i64>, s: &SlowSettings) -> Result<()> {
    if !(0.0..=3600.0).contains(&s.long_query_time) {
        bail!("long_query_time must be between 0 and 3600 seconds");
    }
    let pool = mdb.pool().await?;
    let on = |b: bool| if b { "ON" } else { "OFF" };
    sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
        "SET GLOBAL slow_query_log = {}; SET GLOBAL long_query_time = {}; SET GLOBAL log_queries_not_using_indexes = {};",
        on(s.enabled),
        s.long_query_time,
        on(s.log_queries_not_using_indexes)
    )))
    .execute(&pool)
    .await?;

    let cnf = mdb.panel_cnf_path();
    if cnf.exists() {
        let mut text = std::fs::read_to_string(&cnf)?;
        text = super::cnf::set_option(&text, "mariadbd", "slow_query_log", on(s.enabled));
        text = super::cnf::set_option(&text, "mariadbd", "long_query_time", &s.long_query_time.to_string());
        text = super::cnf::set_option(&text, "mariadbd", "log_queries_not_using_indexes", on(s.log_queries_not_using_indexes));
        super::files::write_validated(db, mdb, user_id, &cnf, &text, "Slow query log settings").await?;
    }
    Ok(())
}

pub async fn clear(mdb: &MariaDb) -> Result<()> {
    let path = log_path(mdb).await?;
    if path.exists() {
        std::fs::OpenOptions::new().write(true).truncate(true).open(&path)?;
    }
    let pool = mdb.pool().await?;
    sqlx::query("FLUSH SLOW LOGS").execute(&pool).await?;
    Ok(())
}

#[derive(Debug, Clone, Serialize)]
pub struct SlowEntry {
    pub time: Option<String>,
    pub user_host: String,
    pub db: Option<String>,
    pub query_time: f64,
    pub lock_time: f64,
    pub rows_sent: u64,
    pub rows_examined: u64,
    pub query: String,
}

#[derive(Debug, Serialize)]
pub struct SlowGroup {
    pub fingerprint: String,
    pub count: u64,
    pub total_time: f64,
    pub avg_time: f64,
    pub max_time: f64,
    pub avg_rows_examined: f64,
    pub avg_rows_sent: f64,
    pub last_seen: Option<String>,
    pub sample: String,
    pub db: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct SlowReport {
    pub settings: SlowSettings,
    pub total_entries: usize,
    pub truncated: bool,
    pub groups: Vec<SlowGroup>,
    pub recent: Vec<SlowEntry>,
}

pub async fn report(mdb: &MariaDb) -> Result<SlowReport> {
    let settings = settings(mdb).await?;
    let path = PathBuf::from(&settings.file);
    let (text, truncated) = tokio::task::spawn_blocking(move || read_tail(&path)).await??;
    // The panel's own monitoring queries are noise for the user.
    let entries: Vec<SlowEntry> = parse(&text)
        .into_iter()
        .filter(|e| !e.user_host.starts_with(&format!("{}[", super::ADMIN_USER)))
        .collect();
    let groups = aggregate(&entries);
    let recent = entries.iter().rev().take(50).cloned().collect();
    Ok(SlowReport { settings, total_entries: entries.len(), truncated, groups, recent })
}

fn read_tail(path: &Path) -> Result<(String, bool)> {
    let Ok(mut f) = std::fs::File::open(path) else { return Ok((String::new(), false)) };
    let len = f.metadata()?.len();
    let truncated = len > MAX_READ;
    if truncated {
        f.seek(SeekFrom::Start(len - MAX_READ))?;
    }
    let mut buf = Vec::new();
    f.read_to_end(&mut buf)?;
    Ok((String::from_utf8_lossy(&buf).into_owned(), truncated))
}

static RE_STATS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"Query_time:\s*([\d.]+)\s+Lock_time:\s*([\d.]+)\s+Rows_sent:\s*(\d+)\s+Rows_examined:\s*(\d+)").unwrap()
});
// "Schema: shop  QC_hit: No" — the schema may be empty ("Schema:   QC_hit: No").
static RE_SCHEMA: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"Schema:[ \t]*(\S*)").unwrap());

pub fn parse(text: &str) -> Vec<SlowEntry> {
    let mut out = Vec::new();
    let mut cur: Option<SlowEntry> = None;
    let mut time: Option<String> = None;
    let mut query = String::new();

    let flush = |cur: &mut Option<SlowEntry>, query: &mut String, out: &mut Vec<SlowEntry>| {
        if let Some(mut e) = cur.take() {
            let q = query.trim().trim_end_matches(';').trim().to_string();
            if !q.is_empty() {
                e.query = q;
                out.push(e);
            }
        }
        query.clear();
    };

    for line in text.lines() {
        if let Some(t) = line.strip_prefix("# Time:") {
            flush(&mut cur, &mut query, &mut out);
            time = Some(t.trim().to_string());
        } else if let Some(uh) = line.strip_prefix("# User@Host:") {
            flush(&mut cur, &mut query, &mut out);
            cur = Some(SlowEntry {
                time: time.clone(),
                user_host: uh.split(" Id:").next().unwrap_or(uh).trim().to_string(),
                db: None,
                query_time: 0.0,
                lock_time: 0.0,
                rows_sent: 0,
                rows_examined: 0,
                query: String::new(),
            });
        } else if line.starts_with('#') {
            if let Some(e) = cur.as_mut() {
                if let Some(c) = RE_STATS.captures(line) {
                    e.query_time = c[1].parse().unwrap_or(0.0);
                    e.lock_time = c[2].parse().unwrap_or(0.0);
                    e.rows_sent = c[3].parse().unwrap_or(0);
                    e.rows_examined = c[4].parse().unwrap_or(0);
                }
                if let Some(c) = RE_SCHEMA.captures(line) {
                    let schema = &c[1];
                    if !schema.is_empty() && !schema.ends_with(':') {
                        e.db = Some(schema.to_string());
                    }
                }
            }
        } else if cur.is_some() {
            let t = line.trim();
            if t.starts_with("SET timestamp=") || t.starts_with("use ") && t.ends_with(';') && query.is_empty() {
                if let (Some(e), Some(db)) = (cur.as_mut(), t.strip_prefix("use ")) {
                    e.db = Some(db.trim_end_matches(';').trim_matches('`').to_string());
                }
                continue;
            }
            // Server start-up banners inside the log
            if t.contains("started with:") || t.starts_with("Tcp port:") || t.starts_with("Time") && t.contains("Id Command") {
                continue;
            }
            query.push_str(line);
            query.push('\n');
        }
    }
    flush(&mut cur, &mut query, &mut out);
    out
}

static RE_STR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"'(?:[^'\\]|\\.)*'|"(?:[^"\\]|\\.)*""#).unwrap());
static RE_NUM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b\d+(?:\.\d+)?\b").unwrap());
static RE_LIST: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\(\s*\?(?:\s*,\s*\?)+\s*\)").unwrap());
static RE_WS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").unwrap());
static RE_COMMENT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)/\*.*?\*/|--[^\n]*").unwrap());

/// Normalise a query so that executions differing only in literals group together.
pub fn fingerprint(q: &str) -> String {
    let s = RE_COMMENT.replace_all(q, " ");
    let s = RE_STR.replace_all(&s, "?");
    let s = RE_NUM.replace_all(&s, "?");
    let s = RE_LIST.replace_all(&s, "(?+)");
    let s = RE_WS.replace_all(&s, " ");
    s.trim().to_lowercase()
}

fn aggregate(entries: &[SlowEntry]) -> Vec<SlowGroup> {
    let mut map: HashMap<String, SlowGroup> = HashMap::new();
    for e in entries {
        let fp = fingerprint(&e.query);
        let g = map.entry(fp.clone()).or_insert_with(|| SlowGroup {
            fingerprint: fp,
            count: 0,
            total_time: 0.0,
            avg_time: 0.0,
            max_time: 0.0,
            avg_rows_examined: 0.0,
            avg_rows_sent: 0.0,
            last_seen: None,
            sample: e.query.chars().take(4000).collect(),
            db: e.db.clone(),
        });
        g.count += 1;
        g.total_time += e.query_time;
        g.max_time = g.max_time.max(e.query_time);
        g.avg_rows_examined += e.rows_examined as f64;
        g.avg_rows_sent += e.rows_sent as f64;
        if e.time.is_some() {
            g.last_seen = e.time.clone();
        }
    }
    let mut groups: Vec<SlowGroup> = map
        .into_values()
        .map(|mut g| {
            let n = g.count as f64;
            g.avg_time = g.total_time / n;
            g.avg_rows_examined /= n;
            g.avg_rows_sent /= n;
            g
        })
        .collect();
    groups.sort_by(|a, b| b.total_time.partial_cmp(&a.total_time).unwrap_or(std::cmp::Ordering::Equal));
    groups.truncate(200);
    groups
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOG: &str = "\
/usr/sbin/mariadbd, Version: 12.3.4-MariaDB-log (mariadb.org binary distribution). started with:
Tcp port: 3306  Unix socket: /run/mysqld/mysqld.sock
Time		    Id Command	Argument
# Time: 261214 17:40:01
# User@Host: app[app] @ localhost []
# Thread_id: 31  Schema: shop  QC_hit: No
# Query_time: 2.500000  Lock_time: 0.000100  Rows_sent: 1  Rows_examined: 500000
# Rows_affected: 0  Bytes_sent: 90
SET timestamp=1797248401;
SELECT * FROM orders WHERE customer_id = 42 AND note = 'x';
# User@Host: app[app] @ localhost []
# Thread_id: 31  Schema: shop  QC_hit: No
# Query_time: 3.500000  Lock_time: 0.000100  Rows_sent: 1  Rows_examined: 700000
SET timestamp=1797248402;
SELECT * FROM orders
  WHERE customer_id = 7 AND note = 'yy';
# Time: 261214 17:41:00
# User@Host: root[root] @ localhost []
# Query_time: 1.000000  Lock_time: 0.000000  Rows_sent: 0  Rows_examined: 0
SET timestamp=1797248460;
select sleep(1);
# User@Host: mdbpanel_admin[mdbpanel_admin] @ localhost []
# Thread_id: 9  Schema:   QC_hit: No
# Query_time: 0.6  Lock_time: 0.0  Rows_sent: 1  Rows_examined: 300
SET timestamp=1797248461;
SELECT 1 FROM information_schema.TABLES;
";

    #[test]
    fn parses_entries() {
        let e = parse(LOG);
        assert_eq!(e.len(), 4);
        assert_eq!(e[3].db, None, "empty schema must not capture the next field");
        assert_eq!(e[0].db.as_deref(), Some("shop"));
        assert_eq!(e[0].rows_examined, 500000);
        assert_eq!(e[1].time.as_deref(), Some("261214 17:40:01"));
        assert!(e[1].query.contains("customer_id = 7"));
        assert_eq!(e[2].query, "select sleep(1)");
    }

    #[test]
    fn groups_by_fingerprint() {
        let groups = aggregate(&parse(LOG)[..3]);
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].count, 2);
        assert_eq!(groups[0].total_time, 6.0);
        assert_eq!(groups[0].fingerprint, "select * from orders where customer_id = ? and note = ?");
    }

    #[test]
    fn fingerprint_collapses_lists() {
        assert_eq!(fingerprint("SELECT a FROM t WHERE id IN (1, 2,3) /* x */"), "select a from t where id in (?+)");
    }
}
