//! User-defined backup schedules (cron, server local time) and the scheduler loop.

use super::{Backups, Kind};
use anyhow::{bail, Result};
use chrono::{Local, TimeZone};
use croner::Cron;
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use std::str::FromStr;
use std::time::Duration;

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct Schedule {
    pub id: i64,
    pub name: String,
    pub kind: String,
    pub destination_id: i64,
    pub cron: String,
    pub databases: Option<String>,
    pub keep_count: i64,
    pub keep_days: i64,
    pub enabled: bool,
    pub last_run_at: Option<i64>,
    pub created_at: i64,
}

#[derive(Debug, Serialize)]
pub struct ScheduleView {
    #[serde(flatten)]
    pub schedule: Schedule,
    pub next_run_at: Option<i64>,
    pub databases_list: Option<Vec<String>>,
}

#[derive(Debug, Deserialize)]
pub struct ScheduleInput {
    pub name: String,
    pub kind: String,
    pub destination_id: i64,
    pub cron: String,
    #[serde(default)]
    pub databases: Option<Vec<String>>,
    #[serde(default = "seven")]
    pub keep_count: i64,
    #[serde(default)]
    pub keep_days: i64,
    #[serde(default = "yes")]
    pub enabled: bool,
}
fn seven() -> i64 {
    7
}
fn yes() -> bool {
    true
}

pub fn parse_cron(expr: &str) -> Result<Cron> {
    let e = expr.trim();
    if e.split_whitespace().count() != 5 {
        bail!("Use a 5-field cron expression (minute hour day month weekday)");
    }
    Cron::from_str(e).map_err(|err| anyhow::anyhow!("Invalid cron expression: {err}"))
}

/// Next run strictly after `after` (unix seconds), in server local time.
pub fn next_after(expr: &str, after: i64) -> Option<i64> {
    let cron = parse_cron(expr).ok()?;
    let start = Local.timestamp_opt(after, 0).single()?;
    cron.find_next_occurrence(&start, false).ok().map(|t| t.timestamp())
}

impl ScheduleInput {
    fn validate(&self) -> Result<Kind> {
        if self.name.trim().is_empty() || self.name.len() > 80 {
            bail!("Name is required");
        }
        let kind = Kind::parse(&self.kind)?;
        parse_cron(&self.cron)?;
        // Guard against hammering S3 / the server.
        let min_gap = match kind {
            Kind::Binlog => 60,
            _ => 15 * 60,
        };
        let first = next_after(&self.cron, crate::util::now()).unwrap_or(0);
        let second = next_after(&self.cron, first).unwrap_or(i64::MAX);
        if second - first < min_gap {
            bail!("{} backups can run at most every {} minutes", kind.as_str(), min_gap / 60);
        }
        if !(0..=1000).contains(&self.keep_count) || !(0..=3650).contains(&self.keep_days) {
            bail!("Retention out of range");
        }
        if kind != Kind::Binlog && self.keep_count == 0 && self.keep_days == 0 {
            bail!("Set a retention (number of backups or days) so old backups are cleaned up");
        }
        Ok(kind)
    }

    fn databases_json(&self) -> Option<String> {
        self.databases.as_ref().filter(|d| !d.is_empty()).map(|d| serde_json::to_string(d).unwrap_or_default())
    }
}

pub async fn get(db: &SqlitePool, id: i64) -> Result<Schedule> {
    sqlx::query_as("SELECT * FROM backup_schedules WHERE id = ?")
        .bind(id)
        .fetch_optional(db)
        .await?
        .ok_or_else(|| anyhow::anyhow!("Schedule not found"))
}

pub async fn list(db: &SqlitePool) -> Result<Vec<ScheduleView>> {
    let rows: Vec<Schedule> = sqlx::query_as("SELECT * FROM backup_schedules ORDER BY id").fetch_all(db).await?;
    Ok(rows
        .into_iter()
        .map(|s| ScheduleView {
            next_run_at: if s.enabled { next_after(&s.cron, s.last_run_at.unwrap_or(s.created_at).max(crate::util::now() - 60)) } else { None },
            databases_list: s.databases.as_deref().and_then(|d| serde_json::from_str(d).ok()),
            schedule: s,
        })
        .collect())
}

pub async fn create(db: &SqlitePool, input: &ScheduleInput) -> Result<i64> {
    input.validate()?;
    super::destinations::get(db, input.destination_id).await?;
    let r = sqlx::query(
        "INSERT INTO backup_schedules(name, kind, destination_id, cron, databases, keep_count, keep_days, enabled, created_at) VALUES(?,?,?,?,?,?,?,?,?)",
    )
    .bind(input.name.trim())
    .bind(&input.kind)
    .bind(input.destination_id)
    .bind(input.cron.trim())
    .bind(input.databases_json())
    .bind(input.keep_count)
    .bind(input.keep_days)
    .bind(input.enabled)
    .bind(crate::util::now())
    .execute(db)
    .await?;
    Ok(r.last_insert_rowid())
}

pub async fn update(db: &SqlitePool, id: i64, input: &ScheduleInput) -> Result<()> {
    input.validate()?;
    super::destinations::get(db, input.destination_id).await?;
    sqlx::query("UPDATE backup_schedules SET name=?, kind=?, destination_id=?, cron=?, databases=?, keep_count=?, keep_days=?, enabled=? WHERE id=?")
        .bind(input.name.trim())
        .bind(&input.kind)
        .bind(input.destination_id)
        .bind(input.cron.trim())
        .bind(input.databases_json())
        .bind(input.keep_count)
        .bind(input.keep_days)
        .bind(input.enabled)
        .bind(id)
        .execute(db)
        .await?;
    Ok(())
}

pub async fn delete(db: &SqlitePool, id: i64) -> Result<()> {
    sqlx::query("DELETE FROM backup_schedules WHERE id = ?").bind(id).execute(db).await?;
    Ok(())
}

pub fn job_kind(schedule_id: i64) -> String {
    format!("backup-schedule-{schedule_id}")
}

/// Start the job for a schedule (used by the scheduler and "Run now").
pub async fn launch(b: &Backups, s: &Schedule) -> Result<String> {
    let kind = Kind::parse(&s.kind)?;
    let title = format!("{} backup · {}", match kind { Kind::Physical => "Full physical", Kind::Logical => "Full logical", Kind::Binlog => "Binlog" }, s.name);
    let (bk, dest, sid) = (b.clone(), s.destination_id, s.id);
    let dbs: Option<Vec<String>> = s.databases.as_deref().and_then(|d| serde_json::from_str(d).ok());
    let id = b
        .jobs
        .spawn(&job_kind(s.id), &title, true, move |ctx| async move {
            match kind {
                Kind::Binlog => bk.run_binlog(ctx, dest).await,
                _ => bk.run_full(ctx, dest, kind, Some(sid), dbs).await,
            }
        })
        .await?;
    sqlx::query("UPDATE backup_schedules SET last_run_at = ? WHERE id = ?").bind(crate::util::now()).bind(s.id).execute(&b.db).await?;
    Ok(id)
}

pub fn spawn_scheduler(b: Backups) {
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(30));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tick.tick().await;
            let Ok(rows) = sqlx::query_as::<_, Schedule>("SELECT * FROM backup_schedules WHERE enabled = 1").fetch_all(&b.db).await else { continue };
            let now = crate::util::now();
            for s in rows {
                // Missed runs while the panel was down collapse into one.
                let base = s.last_run_at.unwrap_or(s.created_at);
                let Some(due) = next_after(&s.cron, base) else { continue };
                if due > now {
                    continue;
                }
                if b.jobs.running_of_kind(&job_kind(s.id)).await.ok().flatten().is_some() {
                    continue;
                }
                match launch(&b, &s).await {
                    Ok(id) => tracing::info!("scheduled backup '{}' started (job {id})", s.name),
                    Err(e) => tracing::warn!("scheduled backup '{}' could not start: {e:#}", s.name),
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cron_parsing_and_next() {
        assert!(parse_cron("0 3 * * *").is_ok());
        assert!(parse_cron("*/15 * * * *").is_ok());
        assert!(parse_cron("0 3 * *").is_err());
        assert!(parse_cron("61 * * * *").is_err());
        let t = 1_800_000_000; // arbitrary
        let n = next_after("*/15 * * * *", t).unwrap();
        assert!(n > t && n - t <= 15 * 60);
        assert_eq!(n % 60, 0);
    }

    #[test]
    fn frequency_limits() {
        let mk = |kind: &str, cron: &str| ScheduleInput { name: "x".into(), kind: kind.into(), destination_id: 1, cron: cron.into(), databases: None, keep_count: 7, keep_days: 0, enabled: true };
        assert!(mk("binlog", "*/5 * * * *").validate().is_ok());
        assert!(mk("physical", "*/5 * * * *").validate().is_err());
        assert!(mk("physical", "0 3 * * *").validate().is_ok());
        assert!(mk("logical", "0 */6 * * *").validate().is_ok());
    }
}
