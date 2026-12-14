//! Heuristic tuning advice from host resources, current variables and status counters.

use super::MariaDb;
use anyhow::Result;
use serde::Serialize;
use sqlx::Row;
use std::collections::HashMap;

#[derive(Debug, Serialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Info,
    Warning,
    Critical,
}

#[derive(Debug, Serialize)]
pub struct Recommendation {
    pub name: String,
    pub current: String,
    pub suggested: String,
    pub reason: String,
    pub severity: Severity,
}

pub struct Inputs {
    pub mem_total: u64,
    pub cpus: u64,
    pub vars: HashMap<String, String>,
    pub status: HashMap<String, f64>,
}

const MB: f64 = 1024.0 * 1024.0;

fn fmt_size(bytes: f64) -> String {
    if bytes >= 1024.0 * MB && (bytes / (1024.0 * MB)).fract() == 0.0 {
        format!("{}G", (bytes / (1024.0 * MB)) as u64)
    } else {
        format!("{}M", (bytes / MB).round() as u64)
    }
}

pub fn analyse(i: &Inputs) -> Vec<Recommendation> {
    let v = |k: &str| i.vars.get(k).and_then(|x| x.parse::<f64>().ok()).unwrap_or(0.0);
    let vs = |k: &str| i.vars.get(k).cloned().unwrap_or_default();
    let s = |k: &str| i.status.get(k).copied().unwrap_or(0.0);
    let mem = i.mem_total as f64;
    let uptime = s("uptime").max(1.0);
    let mut out = Vec::new();

    // --- Buffer pool: ~50-70% of RAM on a dedicated DB server.
    let bp = v("innodb_buffer_pool_size");
    let data = s("innodb_buffer_pool_pages_data") * v("innodb_page_size");
    let target = ((mem * if mem >= 8.0 * 1024.0 * MB { 0.65 } else { 0.5 }) / (128.0 * MB)).floor() * 128.0 * MB;
    if mem > 0.0 && target > 0.0 && (bp < target * 0.6 || bp > mem * 0.8) {
        out.push(Recommendation {
            name: "innodb_buffer_pool_size".into(),
            current: fmt_size(bp),
            suggested: fmt_size(target),
            reason: if bp > mem * 0.8 {
                "Buffer pool exceeds 80% of RAM — the OS may start swapping or kill MariaDB.".into()
            } else {
                format!("Only {:.0}% of RAM is used for caching data; a dedicated DB server typically uses 50–70%.", 100.0 * bp / mem)
            },
            severity: if bp > mem * 0.8 { Severity::Critical } else { Severity::Warning },
        });
    }
    // --- Buffer pool hit ratio
    let req = s("innodb_buffer_pool_read_requests");
    if req > 1_000_000.0 {
        let hit = 100.0 * (1.0 - s("innodb_buffer_pool_reads") / req);
        if hit < 99.0 && bp < mem * 0.7 && data >= bp * 0.9 {
            out.push(Recommendation {
                name: "innodb_buffer_pool_size".into(),
                current: fmt_size(bp),
                suggested: fmt_size((bp * 1.5).min(mem * 0.7)),
                reason: format!("Buffer pool hit ratio is {hit:.2}% and the pool is full; more data would fit in memory."),
                severity: Severity::Warning,
            });
        }
    }
    // --- Redo log ~25% of the buffer pool (capped).
    let log = v("innodb_log_file_size");
    let log_target = (bp * 0.25).clamp(128.0 * MB, 4096.0 * MB);
    if log > 0.0 && (log < log_target * 0.5) {
        out.push(Recommendation {
            name: "innodb_log_file_size".into(),
            current: fmt_size(log),
            suggested: fmt_size((log_target / (64.0 * MB)).round() * 64.0 * MB),
            reason: "A small redo log forces frequent checkpoints and hurts write throughput.".into(),
            severity: Severity::Info,
        });
    }
    // --- Connections
    let maxc = v("max_connections");
    let used = s("max_used_connections");
    if maxc > 0.0 && used >= maxc * 0.85 {
        out.push(Recommendation {
            name: "max_connections".into(),
            current: format!("{maxc:.0}"),
            suggested: format!("{:.0}", (maxc * 1.5).max(used + 50.0)),
            reason: format!("Peak usage reached {used:.0} of {maxc:.0} connections ({:.0}%).", 100.0 * used / maxc),
            severity: if used >= maxc { Severity::Critical } else { Severity::Warning },
        });
    }
    // --- Thread cache
    let created = s("threads_created");
    let conns = s("connections").max(1.0);
    let tc = v("thread_cache_size");
    if conns > 1000.0 && created / conns > 0.1 {
        out.push(Recommendation {
            name: "thread_cache_size".into(),
            current: format!("{tc:.0}"),
            suggested: format!("{:.0}", (tc * 2.0).clamp(64.0, 1024.0)),
            reason: format!("{:.0}% of connections create a new thread; a bigger cache avoids that overhead.", 100.0 * created / conns),
            severity: Severity::Info,
        });
    }
    // --- Table open cache
    let opened_rate = s("opened_tables") / uptime * 3600.0;
    let toc = v("table_open_cache");
    if uptime > 3600.0 && opened_rate > 100.0 {
        out.push(Recommendation {
            name: "table_open_cache".into(),
            current: format!("{toc:.0}"),
            suggested: format!("{:.0}", (toc * 2.0).min(65536.0)),
            reason: format!("{opened_rate:.0} tables are opened per hour — the table cache is too small."),
            severity: Severity::Warning,
        });
    }
    // --- Temp tables on disk
    let tmp = s("created_tmp_tables");
    let tmp_disk = s("created_tmp_disk_tables");
    let tts = v("tmp_table_size").min(v("max_heap_table_size"));
    if tmp > 1000.0 && tmp_disk / tmp > 0.25 && tts < 256.0 * MB {
        let suggested = fmt_size((tts * 2.0).min(256.0 * MB));
        out.push(Recommendation {
            name: "tmp_table_size".into(),
            current: fmt_size(v("tmp_table_size")),
            suggested: suggested.clone(),
            reason: format!(
                "{:.0}% of temporary tables spill to disk. Raise tmp_table_size together with max_heap_table_size (both = {suggested}).",
                100.0 * tmp_disk / tmp
            ),
            severity: Severity::Warning,
        });
    }
    // --- I/O threads/capacity on multi-core SSD hosts
    let io = v("innodb_io_capacity");
    if io > 0.0 && io < 1000.0 && i.cpus >= 2 {
        out.push(Recommendation {
            name: "innodb_io_capacity".into(),
            current: format!("{io:.0}"),
            suggested: "1000".into(),
            reason: "Most VPS disks are SSD/NVMe; a higher I/O capacity lets InnoDB flush faster.".into(),
            severity: Severity::Info,
        });
    }
    // --- Slow log disabled
    if vs("slow_query_log") == "OFF" {
        out.push(Recommendation {
            name: "slow_query_log".into(),
            current: "OFF".into(),
            suggested: "ON".into(),
            reason: "Without the slow query log you can't see which queries need optimisation.".into(),
            severity: Severity::Info,
        });
    }
    // --- Durability
    if vs("innodb_flush_log_at_trx_commit") != "1" && !vs("innodb_flush_log_at_trx_commit").is_empty() {
        out.push(Recommendation {
            name: "innodb_flush_log_at_trx_commit".into(),
            current: vs("innodb_flush_log_at_trx_commit"),
            suggested: "1".into(),
            reason: "Values other than 1 can lose up to a second of committed transactions on a crash.".into(),
            severity: Severity::Warning,
        });
    }
    if vs("sync_binlog") != "1" && vs("log_bin") == "ON" {
        out.push(Recommendation {
            name: "sync_binlog".into(),
            current: vs("sync_binlog"),
            suggested: "1".into(),
            reason: "With sync_binlog != 1 the binary log (used for point-in-time restore) can lose transactions on a crash.".into(),
            severity: Severity::Warning,
        });
    }
    out
}

pub async fn recommendations(mdb: &MariaDb) -> Result<Vec<Recommendation>> {
    let pool = mdb.pool().await?;
    let vars: HashMap<String, String> = sqlx::query("SELECT LOWER(VARIABLE_NAME), VARIABLE_VALUE FROM information_schema.GLOBAL_VARIABLES")
        .fetch_all(&pool)
        .await?
        .into_iter()
        .filter_map(|r| Some((r.try_get::<String, _>(0).ok()?, r.try_get::<String, _>(1).ok()?)))
        .collect();
    let status: HashMap<String, f64> = sqlx::query("SHOW GLOBAL STATUS")
        .fetch_all(&pool)
        .await?
        .into_iter()
        .filter_map(|r| Some((r.try_get::<String, _>(0).ok()?.to_ascii_lowercase(), r.try_get::<String, _>(1).ok()?.parse().ok()?)))
        .collect();
    let (mem_total, cpus) = sysinfo::System::new()
        .map(|mut s| {
            s.refresh_memory();
            s.refresh_cpu_list(sysinfo::CpuRefreshKind::nothing());
            (s.total_memory(), s.cpus().len() as u64)
        })
        .unwrap_or((0, 1));
    Ok(analyse(&Inputs { mem_total, cpus, vars, status }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inputs(vars: &[(&str, &str)], status: &[(&str, f64)]) -> Inputs {
        Inputs {
            mem_total: 8 * 1024 * 1024 * 1024,
            cpus: 4,
            vars: vars.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
            status: status.iter().map(|(k, v)| (k.to_string(), *v)).collect(),
        }
    }

    #[test]
    fn small_buffer_pool_flagged() {
        let r = analyse(&inputs(&[("innodb_buffer_pool_size", "134217728")], &[]));
        let bp = r.iter().find(|r| r.name == "innodb_buffer_pool_size").unwrap();
        assert_eq!(bp.suggested, "5248M");
    }

    #[test]
    fn saturated_connections_flagged() {
        let r = analyse(&inputs(&[("max_connections", "100")], &[("max_used_connections", 100.0)]));
        let c = r.iter().find(|r| r.name == "max_connections").unwrap();
        assert_eq!(c.severity, Severity::Critical);
    }

    #[test]
    fn healthy_config_is_quiet() {
        let r = analyse(&inputs(
            &[
                ("innodb_buffer_pool_size", &(5u64 << 30).to_string()),
                ("innodb_log_file_size", &(1u64 << 30).to_string()),
                ("max_connections", "200"),
                ("innodb_io_capacity", "2000"),
                ("slow_query_log", "ON"),
                ("innodb_flush_log_at_trx_commit", "1"),
                ("sync_binlog", "1"),
                ("log_bin", "ON"),
            ],
            &[("max_used_connections", 20.0), ("uptime", 100.0)],
        ));
        assert!(r.is_empty(), "{r:?}");
    }
}
