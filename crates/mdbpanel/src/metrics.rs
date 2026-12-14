//! Background metrics collector.
//!
//! Every tick it samples OS counters (/proc) and `SHOW GLOBAL STATUS`, turns
//! monotonically increasing counters into per-second rates, and stores one JSON
//! row in SQLite. History is kept for 24h and downsampled on read.

use crate::mariadb::MariaDb;
use crate::util::now;
use anyhow::Result;
use serde::{Deserialize, Serialize};
use sqlx::{Row, SqlitePool};
use std::collections::HashMap;
use std::time::{Duration, Instant};

pub const TICK: Duration = Duration::from_secs(5);
pub const RETENTION_SECS: i64 = 24 * 3600;
const MAX_POINTS: usize = 360;

/// One stored sample. MariaDB fields are absent while the server is down.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Sample {
    pub ts: i64,
    // --- OS ---
    pub cpu: f64,
    pub mem_used: f64,
    pub mem_total: f64,
    pub load1: f64,
    pub disk_r_iops: f64,
    pub disk_w_iops: f64,
    pub disk_r_bps: f64,
    pub disk_w_bps: f64,
    pub net_rx_bps: f64,
    pub net_tx_bps: f64,
    // --- MariaDB ---
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub db: Option<DbSample>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DbSample {
    pub qps: f64,
    pub tps: f64,
    pub select_ps: f64,
    pub insert_ps: f64,
    pub update_ps: f64,
    pub delete_ps: f64,
    pub threads_connected: f64,
    pub threads_running: f64,
    pub conn_ps: f64,
    pub aborted_ps: f64,
    pub bytes_in_ps: f64,
    pub bytes_out_ps: f64,
    pub rows_read_ps: f64,
    pub rows_inserted_ps: f64,
    pub rows_updated_ps: f64,
    pub rows_deleted_ps: f64,
    pub innodb_reads_ps: f64,
    pub innodb_writes_ps: f64,
    pub bp_hit: f64,
    pub bp_used_pct: f64,
    pub bp_dirty_pct: f64,
    pub slow_ps: f64,
    pub tmp_disk_ps: f64,
    pub lock_waits_ps: f64,
}

// ------------------------------------------------------------------ raw counters

#[derive(Default, Clone)]
struct OsCounters {
    disk_reads: u64,
    disk_writes: u64,
    disk_r_sectors: u64,
    disk_w_sectors: u64,
    net_rx: u64,
    net_tx: u64,
}

fn is_whole_disk(name: &str) -> bool {
    // sda, vda, xvda, nvme0n1, mmcblk0 — but not partitions (sda1, nvme0n1p1) or loop/ram/dm.
    let re_simple = ["sd", "vd", "xvd", "hd"];
    if let Some(p) = re_simple.iter().find(|p| name.starts_with(**p)) {
        let rest = &name[p.len()..];
        return !rest.is_empty() && rest.chars().all(|c| c.is_ascii_lowercase());
    }
    if name.starts_with("nvme") || name.starts_with("mmcblk") {
        return !name.contains('p');
    }
    false
}

fn read_os_counters() -> OsCounters {
    let mut c = OsCounters::default();
    if let Ok(s) = std::fs::read_to_string("/proc/diskstats") {
        for line in s.lines() {
            let f: Vec<&str> = line.split_whitespace().collect();
            if f.len() < 10 || !is_whole_disk(f[2]) {
                continue;
            }
            let n = |i: usize| f[i].parse::<u64>().unwrap_or(0);
            c.disk_reads += n(3);
            c.disk_r_sectors += n(5);
            c.disk_writes += n(7);
            c.disk_w_sectors += n(9);
        }
    }
    if let Ok(s) = std::fs::read_to_string("/proc/net/dev") {
        for line in s.lines().skip(2) {
            let Some((iface, rest)) = line.split_once(':') else { continue };
            let iface = iface.trim();
            if iface == "lo" || iface.starts_with("docker") || iface.starts_with("veth") {
                continue;
            }
            let f: Vec<u64> = rest.split_whitespace().map(|v| v.parse().unwrap_or(0)).collect();
            if f.len() >= 9 {
                c.net_rx += f[0];
                c.net_tx += f[8];
            }
        }
    }
    c
}

type Status = HashMap<String, f64>;

async fn read_db_status(mdb: &MariaDb) -> Option<Status> {
    mdb.socket_path()?;
    let pool = mdb.pool().await.ok()?;
    let rows = sqlx::query("SHOW GLOBAL STATUS").fetch_all(&pool).await.ok()?;
    let mut map = HashMap::with_capacity(rows.len());
    for r in rows {
        let (Ok(k), Ok(v)) = (r.try_get::<String, _>(0), r.try_get::<String, _>(1)) else { continue };
        if let Ok(n) = v.parse::<f64>() {
            map.insert(k.to_ascii_lowercase(), n);
        }
    }
    Some(map)
}

fn pick<'a>(m: &Status, preferred: &'a str, fallback: &'a str) -> &'a str {
    if m.contains_key(preferred) { preferred } else { fallback }
}

fn db_sample(cur: &Status, prev: &Status, dt: f64) -> Option<DbSample> {
    let g = |k: &str| cur.get(k).copied().unwrap_or(0.0);
    // Counter went backwards => server restarted; skip this interval.
    if g("uptime") < prev.get("uptime").copied().unwrap_or(0.0) {
        return None;
    }
    let rate = |k: &str| {
        let d = g(k) - prev.get(k).copied().unwrap_or(0.0);
        if d < 0.0 { 0.0 } else { d / dt }
    };
    let delta = |k: &str| (g(k) - prev.get(k).copied().unwrap_or(0.0)).max(0.0);
    let req = delta("innodb_buffer_pool_read_requests");
    let disk = delta("innodb_buffer_pool_reads");
    let pages_total = g("innodb_buffer_pool_pages_total").max(1.0);
    Some(DbSample {
        qps: rate("questions"),
        tps: rate("com_commit") + rate("com_rollback"),
        select_ps: rate("com_select"),
        insert_ps: rate("com_insert") + rate("com_insert_select") + rate("com_replace"),
        update_ps: rate("com_update") + rate("com_update_multi"),
        delete_ps: rate("com_delete") + rate("com_delete_multi"),
        threads_connected: g("threads_connected"),
        threads_running: g("threads_running"),
        conn_ps: rate("connections"),
        aborted_ps: rate("aborted_connects") + rate("aborted_clients"),
        bytes_in_ps: rate("bytes_received"),
        bytes_out_ps: rate("bytes_sent"),
        // MariaDB 11.x+ dropped Innodb_rows_*; fall back to server/handler counters.
        rows_read_ps: rate(pick(cur, "innodb_rows_read", "rows_read")),
        rows_inserted_ps: rate(pick(cur, "innodb_rows_inserted", "handler_write")),
        rows_updated_ps: rate(pick(cur, "innodb_rows_updated", "handler_update")),
        rows_deleted_ps: rate(pick(cur, "innodb_rows_deleted", "handler_delete")),
        innodb_reads_ps: rate("innodb_data_reads"),
        // page writes + redo log writes
        innodb_writes_ps: rate("innodb_data_writes") + rate("innodb_log_writes"),
        bp_hit: if req > 0.0 { (100.0 * (1.0 - disk / req)).clamp(0.0, 100.0) } else { 100.0 },
        bp_used_pct: 100.0 * (1.0 - g("innodb_buffer_pool_pages_free") / pages_total),
        bp_dirty_pct: 100.0 * g("innodb_buffer_pool_pages_dirty") / pages_total,
        slow_ps: rate("slow_queries"),
        tmp_disk_ps: rate("created_tmp_disk_tables"),
        lock_waits_ps: rate("innodb_row_lock_waits") + rate("table_locks_waited"),
    })
}

// ------------------------------------------------------------------ collector

pub fn spawn_collector(db: SqlitePool, mdb: MariaDb) {
    tokio::spawn(async move {
        let mut sys = match sysinfo::System::new() {
            Ok(s) => s,
            Err(e) => {
                tracing::error!("metrics disabled: {e}");
                return;
            }
        };
        let mut prev_os = read_os_counters();
        let mut prev_db: Option<Status> = read_db_status(&mdb).await;
        let mut prev_at = Instant::now();
        let mut last_prune = Instant::now();
        sys.refresh_cpu_usage();
        let mut ticker = tokio::time::interval(TICK);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        ticker.tick().await;

        loop {
            ticker.tick().await;
            let dt = prev_at.elapsed().as_secs_f64().max(0.5);
            prev_at = Instant::now();

            sys.refresh_cpu_usage();
            sys.refresh_memory();
            let os = read_os_counters();
            let r = |a: u64, b: u64| a.saturating_sub(b) as f64 / dt;
            let mut sample = Sample {
                ts: now(),
                cpu: sys.global_cpu_usage() as f64,
                mem_used: sys.used_memory() as f64,
                mem_total: sys.total_memory() as f64,
                load1: sysinfo::System::load_average().map(|l| l.one).unwrap_or(0.0),
                disk_r_iops: r(os.disk_reads, prev_os.disk_reads),
                disk_w_iops: r(os.disk_writes, prev_os.disk_writes),
                disk_r_bps: r(os.disk_r_sectors, prev_os.disk_r_sectors) * 512.0,
                disk_w_bps: r(os.disk_w_sectors, prev_os.disk_w_sectors) * 512.0,
                net_rx_bps: r(os.net_rx, prev_os.net_rx),
                net_tx_bps: r(os.net_tx, prev_os.net_tx),
                db: None,
            };
            prev_os = os;

            let cur_db = read_db_status(&mdb).await;
            if let (Some(cur), Some(prev)) = (&cur_db, &prev_db) {
                sample.db = db_sample(cur, prev, dt);
            }
            prev_db = cur_db;

            if let Ok(json) = serde_json::to_string(&sample) {
                let _ = sqlx::query("INSERT OR REPLACE INTO metrics(ts, data) VALUES(?, ?)")
                    .bind(sample.ts)
                    .bind(json)
                    .execute(&db)
                    .await;
            }
            if last_prune.elapsed() > Duration::from_secs(600) {
                last_prune = Instant::now();
                let _ = sqlx::query("DELETE FROM metrics WHERE ts < ?").bind(now() - RETENTION_SECS).execute(&db).await;
            }
        }
    });
}

// ------------------------------------------------------------------ queries

#[derive(Serialize)]
pub struct Series {
    /// Seconds between returned points.
    pub step: i64,
    pub points: Vec<Sample>,
}

pub async fn history(db: &SqlitePool, range_secs: i64, since: Option<i64>) -> Result<Series> {
    let range = range_secs.clamp(60, RETENTION_SECS);
    let from = since.map(|s| s + 1).unwrap_or(now() - range);
    let rows: Vec<String> = sqlx::query_scalar("SELECT data FROM metrics WHERE ts >= ? ORDER BY ts")
        .bind(from)
        .fetch_all(db)
        .await?;
    let samples: Vec<Sample> = rows.iter().filter_map(|r| serde_json::from_str(r).ok()).collect();
    let step = ((range as f64 / MAX_POINTS as f64).ceil() as i64).max(TICK.as_secs() as i64);
    if since.is_some() || step <= TICK.as_secs() as i64 {
        return Ok(Series { step: TICK.as_secs() as i64, points: samples });
    }
    Ok(Series { step, points: downsample(&samples, step) })
}

pub async fn latest(db: &SqlitePool) -> Result<Option<Sample>> {
    let row: Option<String> = sqlx::query_scalar("SELECT data FROM metrics ORDER BY ts DESC LIMIT 1")
        .fetch_optional(db)
        .await?;
    Ok(row.and_then(|r| serde_json::from_str(&r).ok()))
}

/// Average samples into fixed `step`-second buckets.
fn downsample(samples: &[Sample], step: i64) -> Vec<Sample> {
    let mut out: Vec<Sample> = Vec::new();
    let mut bucket: Vec<&Sample> = Vec::new();
    let mut bucket_start = None;
    for s in samples {
        let b = s.ts - s.ts.rem_euclid(step);
        if bucket_start.is_some_and(|start| start != b) {
            out.push(average(&bucket, bucket_start.unwrap()));
            bucket.clear();
        }
        bucket_start = Some(b);
        bucket.push(s);
    }
    if let Some(b) = bucket_start {
        out.push(average(&bucket, b));
    }
    out
}

fn average(items: &[&Sample], ts: i64) -> Sample {
    let n = items.len().max(1) as f64;
    let avg = |f: fn(&Sample) -> f64| items.iter().map(|s| f(s)).sum::<f64>() / n;
    let dbs: Vec<&DbSample> = items.iter().filter_map(|s| s.db.as_ref()).collect();
    let db = if dbs.is_empty() {
        None
    } else {
        let m = dbs.len() as f64;
        let a = |f: fn(&DbSample) -> f64| dbs.iter().map(|d| f(d)).sum::<f64>() / m;
        Some(DbSample {
            qps: a(|d| d.qps),
            tps: a(|d| d.tps),
            select_ps: a(|d| d.select_ps),
            insert_ps: a(|d| d.insert_ps),
            update_ps: a(|d| d.update_ps),
            delete_ps: a(|d| d.delete_ps),
            threads_connected: a(|d| d.threads_connected),
            threads_running: a(|d| d.threads_running),
            conn_ps: a(|d| d.conn_ps),
            aborted_ps: a(|d| d.aborted_ps),
            bytes_in_ps: a(|d| d.bytes_in_ps),
            bytes_out_ps: a(|d| d.bytes_out_ps),
            rows_read_ps: a(|d| d.rows_read_ps),
            rows_inserted_ps: a(|d| d.rows_inserted_ps),
            rows_updated_ps: a(|d| d.rows_updated_ps),
            rows_deleted_ps: a(|d| d.rows_deleted_ps),
            innodb_reads_ps: a(|d| d.innodb_reads_ps),
            innodb_writes_ps: a(|d| d.innodb_writes_ps),
            bp_hit: a(|d| d.bp_hit),
            bp_used_pct: a(|d| d.bp_used_pct),
            bp_dirty_pct: a(|d| d.bp_dirty_pct),
            slow_ps: a(|d| d.slow_ps),
            tmp_disk_ps: a(|d| d.tmp_disk_ps),
            lock_waits_ps: a(|d| d.lock_waits_ps),
        })
    };
    Sample {
        ts,
        cpu: avg(|s| s.cpu),
        mem_used: avg(|s| s.mem_used),
        mem_total: avg(|s| s.mem_total),
        load1: avg(|s| s.load1),
        disk_r_iops: avg(|s| s.disk_r_iops),
        disk_w_iops: avg(|s| s.disk_w_iops),
        disk_r_bps: avg(|s| s.disk_r_bps),
        disk_w_bps: avg(|s| s.disk_w_bps),
        net_rx_bps: avg(|s| s.net_rx_bps),
        net_tx_bps: avg(|s| s.net_tx_bps),
        db,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whole_disk_detection() {
        for d in ["sda", "vda", "xvdb", "nvme0n1", "mmcblk0"] {
            assert!(is_whole_disk(d), "{d}");
        }
        for d in ["sda1", "vda15", "nvme0n1p1", "loop0", "dm-0", "sr0", "ram0", "mmcblk0p1"] {
            assert!(!is_whole_disk(d), "{d}");
        }
    }

    #[test]
    fn rates_and_restart_detection() {
        let prev: Status = [("uptime", 100.0), ("questions", 1000.0), ("innodb_buffer_pool_read_requests", 1000.0), ("innodb_buffer_pool_reads", 10.0), ("innodb_buffer_pool_pages_total", 100.0)]
            .into_iter().map(|(k, v)| (k.to_string(), v)).collect();
        let mut cur = prev.clone();
        cur.insert("uptime".into(), 105.0);
        cur.insert("questions".into(), 1500.0);
        cur.insert("innodb_buffer_pool_read_requests".into(), 2000.0);
        cur.insert("innodb_buffer_pool_reads".into(), 20.0);
        let s = db_sample(&cur, &prev, 5.0).unwrap();
        assert_eq!(s.qps, 100.0);
        assert!((s.bp_hit - 99.0).abs() < 1e-9);

        let mut restarted = cur.clone();
        restarted.insert("uptime".into(), 3.0);
        assert!(db_sample(&restarted, &cur, 5.0).is_none());
    }

    #[test]
    fn downsampling_buckets() {
        let samples: Vec<Sample> = (0..12).map(|i| Sample { ts: 1000 + i * 5, cpu: i as f64, ..Default::default() }).collect();
        let out = downsample(&samples, 30);
        assert_eq!(out.len(), 3);
        assert_eq!(out[0].ts, 990);
    }
}
