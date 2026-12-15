//! Alerts and notifications.
//!
//! A background task checks the server every 30 s. Conditions (disk almost full, MariaDB down,
//! replication broken, an overdue backup…) must hold on two checks in a row before they fire and
//! on two checks in a row to clear, so a blip does not page anyone. One-off events (a failed
//! backup job) are sent once. Everything goes to the configured channels and into a history.

pub mod channels;

use crate::cluster;
use crate::state::AppState;
use crate::util::now;
use anyhow::Result;
use channels::{Config, Message};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::time::Duration;

const K_RULES: &str = "alerts.rules";
const K_MUTE: &str = "alerts.mute_until";
const K_REPEAT: &str = "alerts.repeat_hours";
const K_JOBS_SEEN: &str = "alerts.jobs_seen_ts";
const CHECK_SECS: u64 = 30;
const CONFIRM_CHECKS: u32 = 2;

pub struct RuleDef {
    pub id: &'static str,
    pub title: &'static str,
    pub description: &'static str,
    pub severity: &'static str,
    /// (label, default, min, max)
    pub threshold: Option<(&'static str, f64, f64, f64)>,
}

pub const RULES: &[RuleDef] = &[
    RuleDef { id: "job_failed", title: "A background job failed", description: "Backups, restores, certificate renewals, updates and cluster changes that end with an error.", severity: "warning", threshold: None },
    RuleDef { id: "schedule_overdue", title: "A backup schedule is overdue", description: "A scheduled backup has not completed successfully although it was due. Catches silent failures and a stopped scheduler.", severity: "critical", threshold: Some(("Grace period (minutes)", 15.0, 1.0, 1440.0)) },
    RuleDef { id: "mariadb_down", title: "MariaDB is down", description: "The database service is stopped or the panel cannot connect to it.", severity: "critical", threshold: None },
    RuleDef { id: "disk_usage", title: "Disk is filling up", description: "The system disk or the disk holding the database is above the threshold. Critical above 95%.", severity: "warning", threshold: Some(("Used space (%)", 85.0, 50.0, 99.0)) },
    RuleDef { id: "connections", title: "Connections near the limit", description: "Open connections are close to max_connections.", severity: "warning", threshold: Some(("Of max_connections (%)", 85.0, 50.0, 99.0)) },
    RuleDef { id: "replication", title: "Replication is broken or lagging", description: "On a replica: a stopped thread, an error, or lag above the threshold.", severity: "critical", threshold: Some(("Lag (seconds)", 300.0, 10.0, 86400.0)) },
    RuleDef { id: "galera", title: "Galera node is not healthy", description: "The node is not Synced, has lost quorum, or the cluster has fewer nodes than expected.", severity: "critical", threshold: None },
    RuleDef { id: "cert_expiry", title: "HTTPS certificate expires soon", description: "A trusted panel certificate has less than this many days left.", severity: "warning", threshold: Some(("Days left", 14.0, 1.0, 60.0)) },
    RuleDef { id: "login_failures", title: "Many failed sign-ins", description: "Repeated wrong passwords or codes within 10 minutes — someone may be guessing.", severity: "warning", threshold: Some(("Failures in 10 min", 10.0, 3.0, 1000.0)) },
];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuleCfg {
    pub enabled: bool,
    #[serde(default)]
    pub threshold: Option<f64>,
}

pub async fn load_rules(st: &AppState) -> BTreeMap<String, RuleCfg> {
    let saved: HashMap<String, RuleCfg> = crate::db::get_setting(&st.db, K_RULES).await.ok().flatten().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
    RULES
        .iter()
        .map(|d| {
            let c = saved.get(d.id).cloned();
            (d.id.to_string(), RuleCfg { enabled: c.as_ref().map(|c| c.enabled).unwrap_or(true), threshold: d.threshold.map(|(_, def, min, max)| c.and_then(|c| c.threshold).unwrap_or(def).clamp(min, max)) })
        })
        .collect()
}

pub async fn save_rules(st: &AppState, rules: &HashMap<String, RuleCfg>) -> Result<()> {
    let clean: HashMap<&String, &RuleCfg> = rules.iter().filter(|(k, _)| RULES.iter().any(|d| d.id == k.as_str())).collect();
    crate::db::set_setting(&st.db, K_RULES, &serde_json::to_string(&clean)?).await
}

pub async fn repeat_hours(st: &AppState) -> i64 {
    crate::db::get_setting(&st.db, K_REPEAT).await.ok().flatten().and_then(|s| s.parse().ok()).unwrap_or(6).clamp(1, 168)
}

pub async fn set_repeat_hours(st: &AppState, h: i64) -> Result<()> {
    crate::db::set_setting(&st.db, K_REPEAT, &h.clamp(1, 168).to_string()).await
}

pub async fn mute_until(st: &AppState) -> i64 {
    crate::db::get_setting(&st.db, K_MUTE).await.ok().flatten().and_then(|s| s.parse().ok()).unwrap_or(0)
}

pub async fn set_mute(st: &AppState, minutes: i64) -> Result<i64> {
    let until = if minutes <= 0 { 0 } else { now() + minutes.min(60 * 24 * 14) * 60 };
    crate::db::set_setting(&st.db, K_MUTE, &until.to_string()).await?;
    Ok(until)
}

fn sev_rank(s: &str) -> u8 {
    match s {
        "critical" => 3,
        "warning" => 2,
        _ => 1,
    }
}

// ------------------------------------------------------------ channels in the database

#[derive(sqlx::FromRow)]
struct ChannelRow {
    id: i64,
    name: String,
    config_enc: String,
    min_severity: String,
    enabled: i64,
}

pub struct Channel {
    pub id: i64,
    pub name: String,
    pub config: Config,
    pub min_severity: String,
    pub enabled: bool,
}

pub async fn channels(st: &AppState) -> Result<Vec<Channel>> {
    let rows: Vec<ChannelRow> = sqlx::query_as("SELECT id, name, config_enc, min_severity, enabled FROM notify_channels ORDER BY id").fetch_all(&st.db).await?;
    Ok(rows
        .into_iter()
        .filter_map(|r| {
            let config: Config = serde_json::from_str(&st.secrets.decrypt(&r.config_enc).ok()?).ok()?;
            Some(Channel { id: r.id, name: r.name, config, min_severity: r.min_severity, enabled: r.enabled != 0 })
        })
        .collect())
}

pub async fn save_channel(st: &AppState, id: Option<i64>, name: &str, mut config: Config, min_severity: &str, enabled: bool) -> Result<i64> {
    let name = name.trim();
    if name.is_empty() || name.len() > 60 {
        anyhow::bail!("Give the channel a name (up to 60 characters)");
    }
    if !["info", "warning", "critical"].contains(&min_severity) {
        anyhow::bail!("Minimum severity must be info, warning or critical");
    }
    if let Some(id) = id {
        if let Some(old) = channels(st).await?.into_iter().find(|c| c.id == id) {
            config.merge_secrets(&old.config);
        }
    }
    config.validate()?;
    let enc = st.secrets.encrypt(&serde_json::to_string(&config)?)?;
    match id {
        Some(id) => {
            let r = sqlx::query("UPDATE notify_channels SET name = ?, kind = ?, config_enc = ?, min_severity = ?, enabled = ? WHERE id = ?")
                .bind(name)
                .bind(config.kind())
                .bind(&enc)
                .bind(min_severity)
                .bind(enabled as i64)
                .bind(id)
                .execute(&st.db)
                .await?;
            if r.rows_affected() == 0 {
                anyhow::bail!("Channel not found");
            }
            Ok(id)
        }
        None => Ok(sqlx::query("INSERT INTO notify_channels(name, kind, config_enc, min_severity, enabled, created_at) VALUES(?,?,?,?,?,?)")
            .bind(name)
            .bind(config.kind())
            .bind(&enc)
            .bind(min_severity)
            .bind(enabled as i64)
            .bind(now())
            .execute(&st.db)
            .await?
            .last_insert_rowid()),
    }
}

// ------------------------------------------------------------ delivery

fn host() -> String {
    sysinfo::System::host_name().unwrap_or_else(|_| "server".into())
}

/// Send to every enabled channel whose minimum severity admits the message; record the outcome.
pub async fn deliver(st: &AppState, key: &str, m: &Message) {
    let muted = m.status != "test" && mute_until(st).await > now();
    let mut results: Vec<Value> = Vec::new();
    if muted {
        results.push(json!({ "channel": "(muted)", "ok": true, "error": null }));
    } else if let Ok(list) = channels(st).await {
        for c in list.iter().filter(|c| c.enabled && sev_rank(&m.severity) >= sev_rank(&c.min_severity)) {
            let r = tokio::time::timeout(Duration::from_secs(45), c.config.send(m)).await.unwrap_or_else(|_| Err(anyhow::anyhow!("timed out")));
            if let Err(e) = &r {
                tracing::warn!("notification to '{}' failed: {e:#}", c.name);
            }
            results.push(json!({ "channel": c.name, "ok": r.is_ok(), "error": r.err().map(|e| format!("{e:#}")) }));
        }
    }
    let _ = sqlx::query("INSERT INTO alert_log(ts, rule, key, severity, status, message, delivered) VALUES(?,?,?,?,?,?,?)")
        .bind(m.time)
        .bind(&m.rule)
        .bind(key)
        .bind(&m.severity)
        .bind(&m.status)
        .bind(format!("{}\n{}", m.title, m.body).trim())
        .bind(serde_json::to_string(&results).unwrap_or_default())
        .execute(&st.db)
        .await;
    let _ = sqlx::query("DELETE FROM alert_log WHERE id < (SELECT COALESCE(MAX(id), 0) - 1000 FROM alert_log)").execute(&st.db).await;
}

fn message(rule: &str, severity: &str, status: &str, title: String, body: String) -> Message {
    Message { rule: rule.into(), severity: severity.into(), status: status.into(), title, body, host: host(), time: now() }
}

pub async fn send_test(_st: &AppState, config: &Config) -> Result<()> {
    config.send(&message("test", "info", "test", "Test notification".into(), "If you can read this, notifications from DB Server Manager reach you.".into())).await
}

// ------------------------------------------------------------ checks

pub struct Firing {
    pub key: String,
    pub severity: &'static str,
    pub title: String,
    pub body: String,
}

fn firing(key: impl Into<String>, severity: &'static str, title: impl Into<String>, body: impl Into<String>) -> Firing {
    Firing { key: key.into(), severity, title: title.into(), body: body.into() }
}

fn ago(secs: i64) -> String {
    match secs {
        s if s < 90 => format!("{s}s"),
        s if s < 5400 => format!("{} min", s / 60),
        s if s < 172_800 => format!("{:.1} h", s as f64 / 3600.0),
        s => format!("{} days", s / 86_400),
    }
}

async fn check_mariadb_down(st: &AppState) -> Option<Vec<Firing>> {
    st.mariadb.server_binary()?;
    let svc = crate::mariadb::service_info().await;
    if svc.active_state != "active" {
        return Some(vec![firing("mariadb_down", "critical", "MariaDB is not running", format!("The service is '{}' ({}).", svc.active_state, svc.sub_state))]);
    }
    st.mariadb.reset_pool().await;
    match st.mariadb.pool().await {
        Ok(p) => match sqlx::query("SELECT 1").execute(&p).await {
            Ok(_) => Some(vec![]),
            Err(e) => Some(vec![firing("mariadb_down", "critical", "MariaDB does not answer queries", format!("{e}"))]),
        },
        Err(e) => Some(vec![firing("mariadb_down", "critical", "The panel cannot connect to MariaDB", format!("{e:#}"))]),
    }
}

async fn check_disk(st: &AppState, thr: f64) -> Option<Vec<Firing>> {
    let datadirs = vec![std::path::PathBuf::from("/"), std::path::PathBuf::from("/var/lib/mysql"), st.cfg.data_dir.clone()];
    let rows = tokio::task::spawn_blocking(move || {
        let disks = sysinfo::Disks::new_with_refreshed_list().ok()?;
        let mut out: BTreeMap<String, (u64, u64)> = BTreeMap::new();
        for d in &datadirs {
            let best = disks.iter().filter(|x| d.starts_with(x.mount_point())).max_by_key(|x| x.mount_point().as_os_str().len())?;
            out.insert(best.mount_point().to_string_lossy().to_string(), (best.total_space(), best.available_space()));
        }
        Some(out)
    })
    .await
    .ok()??;
    Some(
        rows.into_iter()
            .filter(|(_, (total, _))| *total > 0)
            .filter_map(|(mount, (total, avail))| {
                let pct = (total - avail) as f64 / total as f64 * 100.0;
                (pct >= thr).then(|| {
                    firing(
                        format!("disk:{mount}"),
                        if pct >= 95.0 { "critical" } else { "warning" },
                        format!("Disk {mount} is {pct:.0}% full"),
                        format!("{} free of {}. A full disk stops MariaDB and backups.", crate::alerts::bytes(avail), crate::alerts::bytes(total)),
                    )
                })
            })
            .collect(),
    )
}

pub fn bytes(n: u64) -> String {
    let (mut v, mut u) = (n as f64, 0);
    while v >= 1024.0 && u < 4 {
        v /= 1024.0;
        u += 1;
    }
    format!("{v:.1} {}", ["B", "KiB", "MiB", "GiB", "TiB"][u])
}

async fn check_connections(st: &AppState, thr: f64) -> Option<Vec<Firing>> {
    let pool = st.mariadb.pool().await.ok()?;
    let (max, used): (i64, i64) = sqlx::query_as("SELECT CAST(@@max_connections AS SIGNED), (SELECT CAST(VARIABLE_VALUE AS SIGNED) FROM information_schema.GLOBAL_STATUS WHERE VARIABLE_NAME = 'THREADS_CONNECTED')").fetch_one(&pool).await.ok()?;
    let pct = used as f64 / max.max(1) as f64 * 100.0;
    Some(if pct >= thr { vec![firing("connections", "warning", format!("{used} of {max} connections in use"), format!("That is {pct:.0}% of max_connections. New clients are refused at 100%."))] } else { vec![] })
}

async fn check_replication(st: &AppState, thr: f64) -> Option<Vec<Firing>> {
    if cluster::role(st).await != "replica" {
        return Some(vec![]);
    }
    let pool = st.mariadb.pool().await.ok()?;
    let Some(s) = cluster::replication::slave_status(&pool).await else {
        return Some(vec![firing("replication", "critical", "Replication is not configured", "This server is marked as a replica but follows no primary.")]);
    };
    let g = |k: &str| s.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
    let (io, sql) = (g("Slave_IO_Running"), g("Slave_SQL_Running"));
    if io != "Yes" || sql != "Yes" {
        let err = [g("Last_IO_Error"), g("Last_SQL_Error")].join(" ").trim().to_string();
        return Some(vec![firing("replication", "critical", "Replication has stopped", format!("Receiving: {io}, applying: {sql}.{}", if err.is_empty() { String::new() } else { format!(" {err}") }))]);
    }
    let lag = s.get("Seconds_Behind_Master").and_then(|v| v.as_i64()).unwrap_or(0) as f64;
    Some(if lag >= thr { vec![firing("replication", "warning", format!("Replica is {} behind the primary", ago(lag as i64)), "Reads from this server return old data until it catches up.")] } else { vec![] })
}

async fn check_galera(st: &AppState) -> Option<Vec<Firing>> {
    if cluster::role(st).await != "galera" {
        return Some(vec![]);
    }
    let v = cluster::galera::status(st).await.ok()?;
    if v.get("error").is_some() {
        return None;
    }
    let w = &v["wsrep"];
    if w["local_state"].is_null() {
        // No answer from the node (usually MariaDB is down); "MariaDB is down" covers that.
        return None;
    }
    let (state, status) = (w["local_state"].as_str().unwrap_or("?"), w["cluster_status"].as_str().unwrap_or("?"));
    let size: usize = w["cluster_size"].as_str().and_then(|s| s.parse().ok()).unwrap_or(0);
    let expected = v["nodes"].as_array().map(|a| a.len()).unwrap_or(0);
    let mut problems = Vec::new();
    if state != "Synced" {
        problems.push(format!("this node is '{state}'"));
    }
    if status != "Primary" {
        problems.push(format!("the cluster component is '{status}' (quorum lost)"));
    }
    if size < expected {
        problems.push(format!("only {size} of {expected} nodes are connected"));
    }
    Some(if problems.is_empty() { vec![] } else { vec![firing("galera", "critical", "Galera cluster needs attention", problems.join("; "))] })
}

async fn check_cert(st: &AppState, thr: f64) -> Option<Vec<Firing>> {
    let pem = std::fs::read(st.cfg.tls_dir().join("cert.pem")).ok()?;
    let info = crate::tls::read_cert_info(&pem).ok()?;
    if info.self_signed {
        return Some(vec![]);
    }
    let days = (info.not_after - now()) as f64 / 86400.0;
    Some(if days < thr { vec![firing("cert_expiry", if days < 3.0 { "critical" } else { "warning" }, format!("HTTPS certificate expires in {:.0} days", days.max(0.0)), format!("Issued by {}. Renew it under Settings → HTTPS certificate.", info.issuer))] } else { vec![] })
}

async fn check_logins(st: &AppState, thr: f64) -> Option<Vec<Firing>> {
    let since = now() - 600;
    let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM audit_log WHERE action IN ('auth.login_failed','auth.2fa_failed') AND ts > ?").bind(since).fetch_one(&st.db).await.ok()?;
    if (n as f64) < thr {
        return Some(vec![]);
    }
    let top: Vec<(Option<String>, i64)> = sqlx::query_as("SELECT ip, COUNT(*) FROM audit_log WHERE action IN ('auth.login_failed','auth.2fa_failed') AND ts > ? GROUP BY ip ORDER BY 2 DESC LIMIT 3").bind(since).fetch_all(&st.db).await.unwrap_or_default();
    let ips = top.iter().map(|(ip, c)| format!("{} ({c})", ip.clone().unwrap_or_else(|| "?".into()))).collect::<Vec<_>>().join(", ");
    Some(vec![firing("login_failures", "warning", format!("{n} failed sign-ins in 10 minutes"), format!("Most from: {ips}. The panel blocks an address after 10 failures; consider restricting the panel port in the firewall."))])
}

async fn check_schedules(st: &AppState, grace_min: f64) -> Option<Vec<Firing>> {
    let rows: Vec<(i64, String, String, i64, Option<i64>)> = sqlx::query_as("SELECT id, name, cron, created_at, last_run_at FROM backup_schedules WHERE enabled = 1").fetch_all(&st.db).await.ok()?;
    let ts = now();
    let mut out = Vec::new();
    for (id, name, cron, created, _) in rows {
        let kind = crate::backup::schedules::job_kind(id);
        if st.jobs.running_of_kind(&kind).await.ok().flatten().is_some() {
            continue;
        }
        let last_ok: Option<i64> = sqlx::query_scalar("SELECT MAX(finished_at) FROM jobs WHERE kind = ? AND status = 'success'").bind(&kind).fetch_one(&st.db).await.ok().flatten();
        let base = last_ok.unwrap_or(created);
        let Some(due) = crate::backup::schedules::next_after(&cron, base) else { continue };
        if ts > due + (grace_min * 60.0) as i64 {
            out.push(firing(
                format!("schedule_overdue:{id}"),
                "critical",
                format!("Backup '{name}' is overdue"),
                match last_ok {
                    Some(t) => format!("Last successful run: {} ago. It was due {} ago. Check Jobs & Logs for the error.", ago(ts - t), ago(ts - due)),
                    None => format!("It has never completed successfully (due {} ago). Check Jobs & Logs for the error.", ago(ts - due)),
                },
            ));
        }
    }
    Some(out)
}

/// One-off events: jobs that failed since the last check.
async fn new_failed_jobs(st: &AppState) -> Vec<(String, Firing)> {
    let ts = now();
    let seen: i64 = match crate::db::get_setting(&st.db, K_JOBS_SEEN).await.ok().flatten().and_then(|s| s.parse().ok()) {
        Some(s) => s,
        None => {
            // First run: start from now so old failures do not flood the channels.
            let _ = crate::db::set_setting(&st.db, K_JOBS_SEEN, &ts.to_string()).await;
            return vec![];
        }
    };
    let upto = ts - 2;
    let rows: Vec<(String, String, String, Option<String>)> = sqlx::query_as(
        "SELECT id, kind, title, error FROM jobs WHERE status = 'failed' AND finished_at > ? AND finished_at <= ?
         AND (kind LIKE 'backup%' OR kind IN ('restore','tls.issue','panel.update','mariadb','phpmyadmin') OR kind LIKE 'cluster.%') ORDER BY finished_at",
    )
    .bind(seen)
    .bind(upto)
    .fetch_all(&st.db)
    .await
    .unwrap_or_default();
    let _ = crate::db::set_setting(&st.db, K_JOBS_SEEN, &upto.max(seen).to_string()).await;
    rows.into_iter().map(|(id, kind, title, err)| (kind, firing(format!("job:{id}"), "warning", format!("Job failed: {title}"), err.unwrap_or_default().chars().take(500).collect::<String>()))).collect()
}

// ------------------------------------------------------------ evaluator

#[derive(Default)]
struct Tracker {
    /// key -> (rule, consecutive checks it was firing)
    seen: HashMap<String, (&'static str, u32)>,
    clear: HashMap<String, u32>,
    /// job kind -> (last notification time, failures suppressed since)
    job_events: HashMap<String, (i64, u32)>,
}

/// At most one failure notification per kind of job per hour; "overdue" covers persistent trouble.
const JOB_EVENT_GAP_SECS: i64 = 3600;

async fn tick(st: &AppState, t: &mut Tracker) {
    let rules = load_rules(st).await;
    let on = |id: &str| rules.get(id).is_some_and(|r| r.enabled);
    let thr = |id: &str| rules.get(id).and_then(|r| r.threshold).unwrap_or(0.0);

    // Per rule: Some(list) = evaluated, None = could not tell (keeps current state).
    let mut results: Vec<(&'static str, Option<Vec<Firing>>)> = Vec::new();
    if on("mariadb_down") {
        results.push(("mariadb_down", check_mariadb_down(st).await));
    }
    if on("disk_usage") {
        results.push(("disk_usage", check_disk(st, thr("disk_usage")).await));
    }
    if on("connections") {
        results.push(("connections", check_connections(st, thr("connections")).await));
    }
    if on("replication") {
        results.push(("replication", check_replication(st, thr("replication")).await));
    }
    if on("galera") {
        results.push(("galera", check_galera(st).await));
    }
    if on("cert_expiry") {
        results.push(("cert_expiry", check_cert(st, thr("cert_expiry")).await));
    }
    if on("login_failures") {
        results.push(("login_failures", check_logins(st, thr("login_failures")).await));
    }
    if on("schedule_overdue") {
        results.push(("schedule_overdue", check_schedules(st, thr("schedule_overdue")).await));
    }

    let active: Vec<(String, String, String, i64, i64, String)> = sqlx::query_as("SELECT key, rule, severity, since, notified_at, message FROM alert_state").fetch_all(&st.db).await.unwrap_or_default();
    let repeat = repeat_hours(st).await * 3600;
    let ts = now();

    for (rule, res) in &results {
        let Some(list) = res else { continue };
        let mut present: Vec<&str> = Vec::new();
        for f in list {
            present.push(&f.key);
            t.clear.remove(&f.key);
            let n = &mut t.seen.entry(f.key.clone()).or_insert((rule, 0)).1;
            *n += 1;
            let existing = active.iter().find(|a| a.0 == f.key);
            match existing {
                None if *n >= CONFIRM_CHECKS => {
                    let _ = sqlx::query("INSERT OR REPLACE INTO alert_state(key, rule, severity, message, since, notified_at) VALUES(?,?,?,?,?,?)").bind(&f.key).bind(rule).bind(f.severity).bind(format!("{}\n{}", f.title, f.body)).bind(ts).bind(ts).execute(&st.db).await;
                    deliver(st, &f.key, &message(rule, f.severity, "firing", f.title.clone(), f.body.clone())).await;
                }
                Some(a) if ts - a.4 >= repeat => {
                    let _ = sqlx::query("UPDATE alert_state SET notified_at = ?, message = ?, severity = ? WHERE key = ?").bind(ts).bind(format!("{}\n{}", f.title, f.body)).bind(f.severity).bind(&f.key).execute(&st.db).await;
                    deliver(st, &f.key, &message(rule, f.severity, "reminder", format!("Still firing: {}", f.title), f.body.clone())).await;
                }
                Some(a) if a.2 != f.severity => {
                    // Severity changed (e.g. disk 90% -> 96%): tell people.
                    let _ = sqlx::query("UPDATE alert_state SET severity = ?, message = ?, notified_at = ? WHERE key = ?").bind(f.severity).bind(format!("{}\n{}", f.title, f.body)).bind(ts).bind(&f.key).execute(&st.db).await;
                    deliver(st, &f.key, &message(rule, f.severity, "firing", f.title.clone(), f.body.clone())).await;
                }
                _ => {}
            }
        }
        // Anything of this rule that was active but is no longer reported may be clearing.
        for a in active.iter().filter(|a| a.1 == *rule && !present.contains(&a.0.as_str())) {
            t.seen.remove(&a.0);
            let n = t.clear.entry(a.0.clone()).and_modify(|n| *n += 1).or_insert(1);
            if *n >= CONFIRM_CHECKS {
                t.clear.remove(&a.0);
                let _ = sqlx::query("DELETE FROM alert_state WHERE key = ?").bind(&a.0).execute(&st.db).await;
                let headline = a.5.lines().next().unwrap_or("");
                deliver(st, &a.0, &message(rule, &a.2, "resolved", format!("Resolved: {headline}"), format!("It was firing for {}.", ago(ts - a.3)))).await;
            }
        }
        // Forget counters of this rule's keys that are no longer reported.
        t.seen.retain(|k, (r, _)| r != rule || present.contains(&k.as_str()));
    }

    // Turned-off rules: drop their active alerts quietly.
    for a in active.iter().filter(|a| !on(&a.1)) {
        let _ = sqlx::query("DELETE FROM alert_state WHERE key = ?").bind(&a.0).execute(&st.db).await;
    }

    if on("job_failed") {
        for (kind, mut f) in new_failed_jobs(st).await {
            let e = t.job_events.entry(kind).or_insert((0, 0));
            if ts - e.0 < JOB_EVENT_GAP_SECS {
                e.1 += 1;
                continue;
            }
            if e.1 > 0 {
                f.body.push_str(&format!("\n({} similar failures in the last hour were not sent.)", e.1));
            }
            *e = (ts, 0);
            deliver(st, &f.key, &message("job_failed", f.severity, "event", f.title, f.body)).await;
        }
    }
}

pub fn spawn_evaluator(st: AppState) {
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(45)).await;
        let mut t = Tracker::default();
        let mut tick_timer = tokio::time::interval(Duration::from_secs(CHECK_SECS));
        tick_timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tick_timer.tick().await;
            tick(&st, &mut t).await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats() {
        assert_eq!(ago(30), "30s");
        assert_eq!(ago(600), "10 min");
        assert_eq!(ago(7200), "2.0 h");
        assert_eq!(ago(3 * 86_400), "3 days");
        assert_eq!(bytes(1536), "1.5 KiB");
        assert_eq!(bytes(5 * 1024 * 1024 * 1024), "5.0 GiB");
    }

    #[test]
    fn severity_order() {
        assert!(sev_rank("critical") > sev_rank("warning"));
        assert!(sev_rank("warning") > sev_rank("info"));
        assert_eq!(sev_rank("anything"), 1);
    }

    #[test]
    fn rule_ids_are_unique_and_thresholds_sane() {
        let mut ids: Vec<_> = RULES.iter().map(|r| r.id).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), RULES.len());
        for r in RULES {
            if let Some((_, def, min, max)) = r.threshold {
                assert!(min <= def && def <= max, "{}", r.id);
            }
        }
    }
}
