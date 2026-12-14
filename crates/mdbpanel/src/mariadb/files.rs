//! MariaDB option files: listing, validated writes with history, rollback.

use super::{MariaDb, ServiceAction};
use crate::osinfo::OsFamily;
use anyhow::{anyhow, bail, Context, Result};
use serde::Serialize;
use sqlx::SqlitePool;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::process::Command;

const MAX_FILE: u64 = 512 * 1024;

#[derive(Debug, Serialize)]
pub struct ConfFile {
    pub path: String,
    /// Where a symlink points to (we edit the target).
    pub target: Option<String>,
    pub size: u64,
    pub modified: i64,
    /// The panel-managed file.
    pub managed: bool,
}

fn candidates(family: OsFamily) -> (Vec<&'static str>, Vec<&'static str>) {
    match family {
        OsFamily::Rhel => (vec!["/etc/my.cnf"], vec!["/etc/my.cnf.d"]),
        _ => (
            vec!["/etc/mysql/my.cnf", "/etc/mysql/mariadb.cnf"],
            vec!["/etc/mysql/conf.d", "/etc/mysql/mariadb.conf.d"],
        ),
    }
}

pub fn list(mdb: &MariaDb) -> Vec<ConfFile> {
    let (files, dirs) = candidates(mdb.os.family);
    let mut paths: Vec<PathBuf> = files.iter().map(PathBuf::from).collect();
    for d in dirs {
        if let Ok(rd) = std::fs::read_dir(d) {
            let mut found: Vec<PathBuf> = rd
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|e| e == "cnf"))
                .collect();
            found.sort();
            paths.extend(found);
        }
    }
    let managed = mdb.panel_cnf_path();
    let mut seen_targets = std::collections::HashSet::new();
    paths
        .into_iter()
        .filter_map(|p| {
            let meta = std::fs::metadata(&p).ok()?;
            if !meta.is_file() {
                return None;
            }
            let canon = std::fs::canonicalize(&p).ok()?;
            // my.cnf is usually a symlink to mariadb.cnf: show it once.
            if !seen_targets.insert(canon.clone()) {
                return None;
            }
            let modified = meta
                .modified()
                .ok()
                .and_then(|m| m.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0);
            Some(ConfFile {
                managed: p == managed,
                target: (canon != p).then(|| canon.display().to_string()),
                path: p.display().to_string(),
                size: meta.len(),
                modified,
            })
        })
        .collect()
}

/// Resolve a user-supplied path to an allowed option file (canonical path).
pub fn resolve_allowed(mdb: &MariaDb, path: &str) -> Result<PathBuf> {
    let allowed = list(mdb);
    let hit = allowed
        .iter()
        .find(|f| f.path == path || f.target.as_deref() == Some(path))
        .ok_or_else(|| anyhow!("not a MariaDB option file managed by the panel"))?;
    Ok(PathBuf::from(hit.target.as_deref().unwrap_or(&hit.path)))
}

pub fn read(path: &Path) -> Result<String> {
    let meta = std::fs::metadata(path)?;
    if meta.len() > MAX_FILE {
        bail!("file is too large to edit ({} bytes)", meta.len());
    }
    Ok(std::fs::read_to_string(path)?)
}

/// Parse the full option-file set the way the server would.
/// Returns Err(output) if MariaDB rejects it.
pub async fn validate(mdb: &MariaDb) -> Result<()> {
    let Some(bin) = mdb.server_binary() else { return Ok(()) };
    let out = tokio::time::timeout(
        Duration::from_secs(30),
        Command::new(bin).args(["--help", "--verbose", "--user=mysql"]).output(),
    )
    .await
    .context("config validation timed out")??;
    let stderr = String::from_utf8_lossy(&out.stderr);
    let errors: Vec<&str> = stderr.lines().filter(|l| l.contains("[ERROR]") || l.contains("unknown variable") || l.contains("unknown option")).collect();
    if !out.status.success() || !errors.is_empty() {
        let msg = if errors.is_empty() { stderr.lines().last().unwrap_or("").to_string() } else { errors.join("\n") };
        bail!("MariaDB rejected the configuration:\n{}", clean(&msg));
    }
    Ok(())
}

/// Strip timestamps "2026-12-14 18:15:04 0 [ERROR] " from log lines.
fn clean(s: &str) -> String {
    s.lines()
        .map(|l| match l.find("[ERROR] ") {
            Some(i) => &l[i + 8..],
            None => l,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Write `content` to `path`, validate the whole configuration and record history.
/// On validation failure the previous content is restored.
pub async fn write_validated(db: &SqlitePool, mdb: &MariaDb, user_id: Option<i64>, path: &Path, content: &str, note: &str) -> Result<()> {
    let before = std::fs::read_to_string(path).unwrap_or_default();
    if before == content {
        return Ok(());
    }
    if content.len() as u64 > MAX_FILE {
        bail!("content too large");
    }
    let normalized = if content.ends_with('\n') { content.to_string() } else { format!("{content}\n") };
    write_preserving_mode(path, &normalized)?;
    if let Err(e) = validate(mdb).await {
        write_preserving_mode(path, &before)?;
        return Err(e);
    }
    record(db, user_id, path, &before, &normalized, note).await
}

async fn record(db: &SqlitePool, user_id: Option<i64>, path: &Path, before: &str, after: &str, note: &str) -> Result<()> {
    sqlx::query("INSERT INTO config_history(ts, user_id, path, content_before, content_after, note) VALUES(?,?,?,?,?,?)")
        .bind(crate::util::now())
        .bind(user_id)
        .bind(path.display().to_string())
        .bind(before)
        .bind(after)
        .bind(note)
        .execute(db)
        .await?;
    Ok(())
}

fn write_preserving_mode(path: &Path, content: &str) -> Result<()> {
    let tmp = path.with_extension("cnf.mdbpanel-tmp");
    std::fs::write(&tmp, content)?;
    if let Ok(meta) = std::fs::metadata(path) {
        let _ = std::fs::set_permissions(&tmp, meta.permissions());
    } else {
        crate::config::set_mode(&tmp, 0o644);
    }
    std::fs::rename(&tmp, path)?;
    Ok(())
}

/// Save a file and optionally restart; if the restart fails the old content is
/// restored and MariaDB restarted again.
pub async fn save_and_maybe_restart(
    db: &SqlitePool,
    mdb: &MariaDb,
    user_id: Option<i64>,
    path: &Path,
    content: &str,
    note: &str,
    restart: bool,
) -> Result<()> {
    let before = std::fs::read_to_string(path).unwrap_or_default();
    write_validated(db, mdb, user_id, path, content, note).await?;
    if restart {
        mdb.reset_pool().await;
        if let Err(e) = super::service_control(ServiceAction::Restart).await {
            let failed = std::fs::read_to_string(path).unwrap_or_default();
            write_preserving_mode(path, &before)?;
            let _ = record(db, user_id, path, &failed, &before, "Automatic rollback: MariaDB failed to restart").await;
            let recovered = super::service_control(ServiceAction::Restart).await.is_ok();
            bail!(
                "MariaDB failed to restart with the new configuration, so the change was rolled back{}.\n{e:#}",
                if recovered { " and the server restarted with the previous config" } else { " (the server is still down!)" }
            );
        }
    }
    Ok(())
}

/// Reverse a single change (`before` -> `after`) on top of `current`, keeping
/// any later edits. Fails if later edits touched the same lines.
pub fn reverse_apply(before: &str, after: &str, current: &str) -> Result<String> {
    if current == after {
        return Ok(before.to_string());
    }
    let patch = diffy::create_patch(after, before);
    diffy::apply(current, &patch).map_err(|_| {
        anyhow!("Later changes modified the same lines, so this change can't be undone on its own. Restore the whole file version instead, or edit the file manually.")
    })
}

#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct HistoryEntry {
    pub id: i64,
    pub ts: i64,
    pub user_id: Option<i64>,
    pub path: String,
    pub note: Option<String>,
    #[sqlx(default)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content_before: Option<String>,
    #[sqlx(default)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content_after: Option<String>,
}

pub async fn history(db: &SqlitePool, limit: i64) -> Result<Vec<HistoryEntry>> {
    Ok(sqlx::query_as("SELECT id, ts, user_id, path, note FROM config_history ORDER BY id DESC LIMIT ?")
        .bind(limit.clamp(1, 500))
        .fetch_all(db)
        .await?)
}

pub async fn history_entry(db: &SqlitePool, id: i64) -> Result<Option<HistoryEntry>> {
    Ok(sqlx::query_as("SELECT * FROM config_history WHERE id = ?").bind(id).fetch_optional(db).await?)
}

#[cfg(test)]
mod tests {
    use super::*;

    const V1: &str = "[mariadbd]\nport = 3306\nmax_connections = 300\nskip_name_resolve = ON\n\n[galera]\nwsrep_on = OFF\nfile_per_table = ON\n";

    #[test]
    fn undo_keeps_later_changes() {
        let v2 = V1.replace("max_connections = 300", "max_connections = 400");
        let v3 = v2.replace("file_per_table = ON\n", "");
        let out = reverse_apply(V1, &v2, &v3).unwrap();
        assert!(out.contains("max_connections = 300"));
        assert!(!out.contains("file_per_table"), "later deletion must be kept");
    }

    #[test]
    fn conflicting_undo_fails() {
        let v2 = V1.replace("max_connections = 300", "max_connections = 400");
        let v3 = v2.replace("max_connections = 400", "max_connections = 500");
        assert!(reverse_apply(V1, &v2, &v3).is_err());
    }
}
