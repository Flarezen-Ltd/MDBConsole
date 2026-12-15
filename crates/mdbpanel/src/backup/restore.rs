//! Restore: discover panel backups in S3, decrypt the catalog with a recovery
//! key, and restore physical (optionally point-in-time) or logical backups.

use super::pipeline::{stream_from_s3, Sink};
use super::{destinations, keys, Backups, Kind, Manifest, FORMAT};
use crate::jobs::JobCtx;
use crate::mariadb::{self, ServiceAction, ADMIN_USER, SERVICE};
use crate::util::now;
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServerInfo {
    pub server_id: String,
    #[serde(default)]
    pub hostname: String,
    #[serde(default)]
    pub key_id: String,
    #[serde(default)]
    pub updated_at: i64,
    #[serde(default)]
    pub this_server: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct BinlogObject {
    pub name: String,
    pub key: String,
    pub end_ts: i64,
    pub size: u64,
}

#[derive(Debug, Serialize)]
pub struct Catalog {
    pub server: ServerInfo,
    pub key_matches: bool,
    pub backups: Vec<Manifest>,
    pub binlogs: Vec<BinlogObject>,
    /// Latest moment reachable with point-in-time recovery.
    pub pitr_until: Option<i64>,
    pub installed_version: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct RestoreRequest {
    pub destination_id: i64,
    pub server_id: String,
    pub backup_id: String,
    /// Unix time to roll forward to with binary logs (physical only).
    #[serde(default)]
    pub pitr_target: Option<i64>,
    /// Logical: databases to restore (empty = all in the backup).
    #[serde(default)]
    pub databases: Vec<String>,
    /// Logical: also restore users and grants.
    #[serde(default)]
    pub include_users: bool,
}

fn binlog_seq(name: &str) -> u64 {
    name.rsplit('.').next().and_then(|n| n.parse().ok()).unwrap_or(0)
}

/// "mariadb-bin.000012__1797258842.zst.age" -> ("mariadb-bin.000012", 1797258842)
pub fn parse_binlog_key(file: &str) -> Option<(String, i64)> {
    let stem = file.strip_suffix(".zst.age")?;
    let (name, ts) = stem.rsplit_once("__")?;
    Some((name.to_string(), ts.parse().ok()?))
}

/// Same major.minor (e.g. 12.3) is required for physical restores.
pub fn major_minor(v: &str) -> String {
    v.split(['.', '-']).take(2).collect::<Vec<_>>().join(".")
}

impl Backups {
    fn base(&self, dest: &destinations::Destination) -> String {
        format!("{}mdbpanel/v1/", dest.prefix)
    }

    /// All servers that have panel backups in this destination.
    pub async fn scan(&self, dest_id: i64) -> Result<Vec<ServerInfo>> {
        let dest = destinations::get(&self.db, dest_id).await?;
        let s3 = dest.client(&self.secrets)?;
        let me = self.server_id().await?;
        let mut out = Vec::new();
        for p in s3.list_prefixes(&self.base(&dest)).await? {
            let Ok(raw) = s3.get(&format!("{p}server.json")).await else { continue };
            let Ok(v) = serde_json::from_slice::<serde_json::Value>(&raw) else { continue };
            if v["format"].as_str() != Some(FORMAT) {
                continue; // not ours — never offered for restore
            }
            let mut info: ServerInfo = serde_json::from_value(v)?;
            info.this_server = info.server_id == me;
            out.push(info);
        }
        out.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
        Ok(out)
    }

    /// Identity from an explicitly provided key, or the configured one.
    pub async fn resolve_identity(&self, secret: Option<&str>) -> Result<age::pq::Identity> {
        match secret.map(str::trim).filter(|s| !s.is_empty()) {
            Some(s) => keys::parse_identity(s),
            None => self.identity().await.context("Enter the recovery key for these backups"),
        }
    }

    pub async fn catalog(&self, dest_id: i64, server_id: &str, identity: &age::pq::Identity) -> Result<Catalog> {
        if !server_id.chars().all(|c| c.is_ascii_hexdigit() || c == '-') {
            bail!("invalid server id");
        }
        let dest = destinations::get(&self.db, dest_id).await?;
        let s3 = dest.client(&self.secrets)?;
        let root = format!("{}{server_id}/", self.base(&dest));
        let server: ServerInfo = serde_json::from_slice(&s3.get(&format!("{root}server.json")).await?)?;
        let my_key_id = keys::key_id(&identity.to_public().to_string());
        let key_matches = server.key_id == my_key_id;

        let mut backups = Vec::new();
        if key_matches {
            for o in s3.list(&format!("{root}full/")).await? {
                if !o.key.ends_with("/manifest.json.age") {
                    continue;
                }
                let blob = s3.get(&o.key).await?;
                match keys::decrypt_bytes(identity, &blob).ok().and_then(|b| serde_json::from_slice::<Manifest>(&b).ok()) {
                    Some(m) if m.format == FORMAT => backups.push(m),
                    _ => tracing::warn!("skipping unreadable manifest {}", o.key),
                }
            }
        }
        backups.sort_by(|a, b| b.started_at.cmp(&a.started_at));

        let mut binlogs: Vec<BinlogObject> = s3
            .list(&format!("{root}binlog/"))
            .await?
            .into_iter()
            .filter_map(|o| {
                let file = o.key.rsplit('/').next()?.to_string();
                let (name, end_ts) = parse_binlog_key(&file)?;
                Some(BinlogObject { name, key: o.key, end_ts, size: o.size })
            })
            .collect();
        binlogs.sort_by_key(|b| (binlog_seq(&b.name), b.end_ts));

        let oldest_physical = backups.iter().filter(|b| b.kind == Kind::Physical).map(|b| b.finished_at).min();
        let pitr_until = match (oldest_physical, binlogs.last()) {
            (Some(p), Some(last)) if last.end_ts > p => Some(last.end_ts),
            _ => None,
        };
        let installed_version = match self.mdb.server_binary() {
            Some(b) => mariadb::cmd_output(b, &["--version"]).await.ok().map(|v| mariadb::parse_version(&v)),
            None => None,
        };
        Ok(Catalog { server, key_matches, backups, binlogs, pitr_until, installed_version })
    }

    // ================================================================ jobs

    pub async fn restore(&self, ctx: JobCtx, req: RestoreRequest, identity: age::pq::Identity) -> Result<()> {
        ctx.step(2, "Reading backup catalog").await;
        let cat = self.catalog(req.destination_id, &req.server_id, &identity).await?;
        if !cat.key_matches {
            bail!("This recovery key does not belong to these backups (key id mismatch)");
        }
        let manifest = cat.backups.iter().find(|m| m.id == req.backup_id).cloned().context("Backup not found in storage")?;
        let dest = destinations::get(&self.db, req.destination_id).await?;
        let s3 = dest.client(&self.secrets)?;
        ctx.log(&format!(
            "Restoring {} backup {} of {} (MariaDB {}) taken {}",
            manifest.kind.as_str(),
            manifest.id,
            manifest.hostname,
            manifest.mariadb_version,
            chrono::DateTime::from_timestamp(manifest.started_at, 0).map(|d| d.to_rfc3339()).unwrap_or_default()
        ))
        .await;
        let work = self.tmp_dir.join(format!("restore-{}", crate::util::random_token::<4>()));
        std::fs::create_dir_all(&work)?;
        crate::config::set_mode(&work, 0o700);
        let result = match manifest.kind {
            Kind::Physical => self.restore_physical(&ctx, &s3, &manifest, &cat, &req, &identity, &work).await,
            Kind::Logical => self.restore_logical(&ctx, &s3, &manifest, &req, &identity, &work).await,
            Kind::Binlog => bail!("binlog objects are not restored on their own"),
        };
        let _ = std::fs::remove_dir_all(&work);
        result?;
        crate::db::audit(&self.db, None, None, "backup.restore_done", Some(&format!("{} {}", manifest.kind.as_str(), manifest.id))).await;
        Ok(())
    }

    /// Ensure MariaDB is installed (auto-installing the backup's version on a
    /// fresh server) and matches the backup's major version.
    async fn ensure_version(&self, ctx: &JobCtx, manifest: &Manifest) -> Result<()> {
        let want = major_minor(&manifest.mariadb_version);
        match self.mdb.server_binary() {
            None => {
                ctx.log(&format!("MariaDB is not installed — installing {want} to match the backup")).await;
                mariadb::install::install(ctx.clone(), self.mdb.clone(), self.db.clone(), want.clone()).await.context("installing MariaDB")?;
                ctx.log("MariaDB installed, continuing with the restore").await;
                Ok(())
            }
            Some(bin) => {
                let have = mariadb::parse_version(&mariadb::cmd_output(bin, &["--version"]).await?);
                if major_minor(&have) != want {
                    bail!("This physical backup was taken with MariaDB {want}, but {have} is installed. Physical backups need the same major version — use a logical (SQL) backup, or reinstall MariaDB {want}.");
                }
                Ok(())
            }
        }
    }

    async fn datadir(&self) -> PathBuf {
        if let Ok(pool) = self.mdb.pool().await {
            if let Ok(d) = sqlx::query_scalar::<_, String>("SELECT @@datadir").fetch_one(&pool).await {
                return PathBuf::from(d.trim_end_matches('/'));
            }
        }
        PathBuf::from("/var/lib/mysql")
    }

    #[allow(clippy::too_many_arguments)]
    async fn restore_physical(
        &self,
        ctx: &JobCtx,
        s3: &super::s3::S3,
        m: &Manifest,
        cat: &Catalog,
        req: &RestoreRequest,
        identity: &age::pq::Identity,
        work: &Path,
    ) -> Result<()> {
        if let Some(t) = req.pitr_target {
            let until = cat.pitr_until.unwrap_or(0);
            if t < m.finished_at || t > until {
                bail!("Point-in-time target must be between the backup's end and the last uploaded binary log");
            }
        }
        self.ensure_version(ctx, m).await?;
        let obj = m.objects.iter().find(|o| o.role == "mbstream").context("manifest has no data stream")?;
        let free = fs_free(work);
        if free < obj.raw_bytes + obj.raw_bytes / 10 {
            bail!("Not enough free disk space: need ~{} MiB, have {} MiB", obj.raw_bytes / 1048576, free / 1048576);
        }

        ctx.step(15, "Downloading and extracting (live data untouched)").await;
        let staging = work.join("data");
        std::fs::create_dir_all(&staging)?;
        stream_from_s3(
            ctx,
            s3,
            &obj.key,
            identity,
            Sink::Command { program: "mbstream".into(), args: vec!["-x".into(), "-C".into(), staging.display().to_string()] },
            Some(&obj.sha256),
            "data",
        )
        .await?;

        ctx.step(45, "Preparing the backup (crash recovery)").await;
        ctx.run("mariadb-backup", &["--prepare", &format!("--target-dir={}", staging.display())]).await?;
        let binlog_info = std::fs::read_to_string(staging.join("mariadb_backup_binlog_info"))
            .or_else(|_| std::fs::read_to_string(staging.join("xtrabackup_binlog_info")))
            .unwrap_or_default();
        let start_pos: Option<(String, u64)> = binlog_info.split_whitespace().collect::<Vec<_>>().as_slice().get(0..2).and_then(|f| Some((f[0].to_string(), f[1].parse().ok()?)));
        if let Some((f, p)) = &start_pos {
            ctx.log(&format!("Backup is consistent at binary log {f} position {p}")).await;
        }

        // Binlogs are downloaded before touching the live server, too.
        let mut replay: Vec<PathBuf> = Vec::new();
        if let Some(target) = req.pitr_target {
            let (start_file, _) = start_pos.clone().context("backup has no binary log position; point-in-time recovery is not possible")?;
            let needed: Vec<&BinlogObject> = cat
                .binlogs
                .iter()
                .filter(|b| binlog_seq(&b.name) >= binlog_seq(&start_file))
                .scan(false, |done, b| {
                    if *done {
                        return None;
                    }
                    if b.end_ts >= target {
                        *done = true;
                    }
                    Some(b)
                })
                .collect();
            if needed.first().map(|b| b.name != start_file).unwrap_or(true) {
                bail!("Binary log {start_file} (the start of the point-in-time chain) is missing from storage");
            }
            ctx.step(55, &format!("Downloading {} binary log(s)", needed.len())).await;
            for b in needed {
                let path = work.join(&b.name);
                stream_from_s3(ctx, s3, &b.key, identity, Sink::File(path.clone()), None, &b.name).await?;
                replay.push(path);
            }
        }

        ctx.step(65, "Stopping MariaDB and setting the current data aside").await;
        let datadir = self.datadir().await;
        self.mdb.reset_pool().await;
        mariadb::service_control(ServiceAction::Stop).await?;
        let aside = PathBuf::from(format!("{}.pre-restore-{}", datadir.display(), now()));
        if datadir.exists() {
            std::fs::rename(&datadir, &aside).with_context(|| format!("moving {} aside", datadir.display()))?;
            ctx.log(&format!("Previous data kept at {}", aside.display())).await;
        }
        std::fs::create_dir_all(&datadir)?;

        let swap = async {
            ctx.step(72, "Moving restored files into place").await;
            ctx.run("mariadb-backup", &["--move-back", &format!("--target-dir={}", staging.display()), &format!("--datadir={}", datadir.display())]).await?;
            ctx.run("chown", &["-R", "mysql:mysql", &datadir.display().to_string()]).await?;
            if self.mdb.os.family == crate::osinfo::OsFamily::Rhel {
                let _ = ctx.run("restorecon", &["-R", &datadir.display().to_string()]).await;
            }
            ctx.step(80, "Starting MariaDB").await;
            mariadb::service_control(ServiceAction::Start).await?;
            wait_socket(&self.mdb).await
        }
        .await;
        if let Err(e) = swap {
            // Put the old data back so the server is never left empty.
            ctx.log_stream("err", &format!("Restore failed ({e:#}) — putting the previous data back")).await;
            let _ = mariadb::service_control(ServiceAction::Stop).await;
            let failed = PathBuf::from(format!("{}.failed-restore-{}", datadir.display(), now()));
            let _ = std::fs::rename(&datadir, &failed);
            if aside.exists() {
                std::fs::rename(&aside, &datadir)?;
            }
            mariadb::service_control(ServiceAction::Start).await.ok();
            return Err(e);
        }

        self.repair_panel_admin(ctx).await?;

        if let Some(target) = req.pitr_target {
            let (_, pos) = start_pos.unwrap();
            ctx.step(88, "Replaying binary logs to the chosen point in time").await;
            let stop = chrono::DateTime::from_timestamp(target, 0)
                .context("bad target time")?
                .with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M:%S")
                .to_string();
            ctx.log(&format!("Rolling forward until {stop} (server local time)")).await;
            let mut args = vec![format!("--start-position={pos}"), format!("--stop-datetime={stop}")];
            args.extend(replay.iter().map(|p| p.display().to_string()));
            pipe_binlog_replay(ctx, &args).await?;
        }

        ctx.step(95, "Starting a fresh backup epoch").await;
        self.new_epoch().await?;
        ctx.log("Restore complete. New backups go to a fresh folder so the restored history stays intact — run a full physical backup now to re-enable point-in-time recovery.").await;
        ctx.log(&format!("The previous data directory is still at {} — delete it once you're happy with the restore.", aside.display())).await;
        Ok(())
    }

    async fn restore_logical(
        &self,
        ctx: &JobCtx,
        s3: &super::s3::S3,
        m: &Manifest,
        req: &RestoreRequest,
        identity: &age::pq::Identity,
        work: &Path,
    ) -> Result<()> {
        if self.mdb.server_binary().is_none() {
            ctx.log("MariaDB is not installed — installing the latest recommended LTS for this SQL restore").await;
            let versions = self.mdb.versions.get(&self.mdb.os, false).await?;
            let v = versions.iter().find(|v| v.recommended).or_else(|| versions.iter().find(|v| v.available)).context("no MariaDB version available for this OS")?;
            mariadb::install::install(ctx.clone(), self.mdb.clone(), self.db.clone(), v.id.clone()).await?;
        }
        if self.mdb.socket_path().is_none() {
            bail!("MariaDB is not running");
        }
        let selected: Vec<_> = m
            .objects
            .iter()
            .filter(|o| o.role == "database" && (req.databases.is_empty() || o.database.as_ref().is_some_and(|d| req.databases.contains(d))))
            .collect();
        if selected.is_empty() {
            bail!("None of the selected databases are in this backup");
        }
        let total = selected.len() + usize::from(req.include_users);
        for (i, o) in selected.iter().enumerate() {
            let db = o.database.clone().unwrap_or_default();
            ctx.step(10 + (80 * i / total) as i64, &format!("Restoring database {db}")).await;
            if fs_free(work) < o.raw_bytes + o.raw_bytes / 10 {
                bail!("Not enough free disk space to stage {db}");
            }
            let file = work.join(format!("{db}.sql"));
            stream_from_s3(ctx, s3, &o.key, identity, Sink::File(file.clone()), Some(&o.sha256), &db).await?;
            apply_sql(ctx, &file).await.with_context(|| format!("applying {db}"))?;
            let _ = std::fs::remove_file(&file);
            ctx.log(&format!("  ✓ {db} restored")).await;
        }
        if req.include_users {
            if let Some(o) = m.objects.iter().find(|o| o.role == "users") {
                ctx.step(90, "Restoring users and grants").await;
                let file = work.join("users.sql");
                stream_from_s3(ctx, s3, &o.key, identity, Sink::File(file.clone()), Some(&o.sha256), "users").await?;
                let filtered = filter_users_sql(&std::fs::read_to_string(&file)?);
                std::fs::write(&file, filtered)?;
                apply_sql(ctx, &file).await.context("applying users")?;
            }
        }
        self.repair_panel_admin(ctx).await?;
        ctx.log("SQL restore complete").await;
        Ok(())
    }

    /// The restored `mysql` schema came from another server: re-create the
    /// panel's admin account with this panel's secret (root uses unix_socket).
    pub async fn repair_panel_admin(&self, ctx: &JobCtx) -> Result<()> {
        self.repair_panel_admin_inner(ctx).await?;
        self.drop_stale_pma_accounts(ctx).await;
        Ok(())
    }

    /// Temporary phpMyAdmin sign-on accounts (full privileges) come back with the data but
    /// this panel doesn't know about them, so it would never clean them up.
    async fn drop_stale_pma_accounts(&self, ctx: &JobCtx) {
        let Ok(pool) = self.mdb.pool().await else { return };
        let rows: Vec<(String, String)> = sqlx::query_as("SELECT User, Host FROM mysql.user WHERE User LIKE 'mdbpanel\\_pma\\_%'")
            .fetch_all(&pool)
            .await
            .unwrap_or_default();
        for (u, h) in &rows {
            let sql = format!("DROP USER IF EXISTS {}", crate::mariadb::sqlutil::account(u, h));
            let _ = sqlx::raw_sql(sqlx::AssertSqlSafe(sql)).execute(&pool).await;
        }
        if !rows.is_empty() {
            ctx.log(&format!("Removed {} stale phpMyAdmin sign-on account(s) that came back with the data", rows.len())).await;
        }
    }

    async fn repair_panel_admin_inner(&self, ctx: &JobCtx) -> Result<()> {
        let (user, pass, _) = match self.mdb.admin_credentials() {
            Ok(c) => c,
            Err(_) => return Ok(()),
        };
        self.mdb.reset_pool().await;
        if self.mdb.pool().await.is_ok() {
            return Ok(());
        }
        ctx.log("Re-creating the panel's database account on the restored server").await;
        let sql = format!(
            "CREATE USER IF NOT EXISTS '{user}'@'localhost' IDENTIFIED VIA mysql_native_password USING PASSWORD('{pass}');\n\
             ALTER USER '{user}'@'localhost' IDENTIFIED VIA mysql_native_password USING PASSWORD('{pass}');\n\
             GRANT ALL PRIVILEGES ON *.* TO '{user}'@'localhost' WITH GRANT OPTION;\nFLUSH PRIVILEGES;\n"
        );
        ctx.run_stdin("mariadb", &["--protocol=socket", "-uroot"], &sql).await?;
        self.mdb.reset_pool().await;
        self.mdb.pool().await.with_context(|| format!("panel still cannot connect to MariaDB as {ADMIN_USER} after the restore"))?;
        Ok(())
    }

    /// After a restore the binlog sequence restarts; continue in a new folder.
    pub async fn new_epoch(&self) -> Result<()> {
        let id = uuid::Uuid::new_v4().to_string();
        crate::db::set_setting(&self.db, "server.uuid", &id).await?;
        sqlx::query("DELETE FROM binlog_uploads").execute(&self.db).await?;
        Ok(())
    }
}

/// Drop statements for accounts that must not be overwritten on this server.
pub fn filter_users_sql(sql: &str) -> String {
    let protected = ["`root`@", "`mariadb.sys`@", "`mysql`@", "`mdbpanel_", "'root'@", "'mariadb.sys'@", "'mysql'@", "'mdbpanel_"];
    sql.lines().filter(|l| !protected.iter().any(|p| l.contains(p))).collect::<Vec<_>>().join("\n") + "\n"
}

fn fs_free(path: &Path) -> u64 {
    let disks = sysinfo::Disks::new_with_refreshed_list().ok();
    let canon = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    disks
        .as_ref()
        .and_then(|d| d.iter().filter(|x| canon.starts_with(x.mount_point())).max_by_key(|x| x.mount_point().as_os_str().len()).map(|x| x.available_space()))
        .unwrap_or(u64::MAX)
}

async fn wait_socket(mdb: &crate::mariadb::MariaDb) -> Result<()> {
    for _ in 0..60 {
        if mdb.socket_path().is_some() {
            return Ok(());
        }
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    }
    bail!("MariaDB did not come up after the restore (check journalctl -u {SERVICE})")
}

async fn apply_sql(ctx: &JobCtx, file: &Path) -> Result<()> {
    let f = std::fs::File::open(file)?;
    let out = tokio::process::Command::new("mariadb")
        .args(["--protocol=socket", "-uroot", "--default-character-set=utf8mb4", "--binary-mode"])
        .stdin(std::process::Stdio::from(f))
        .output()
        .await?;
    for l in String::from_utf8_lossy(&out.stderr).lines().take(50) {
        ctx.log_stream("err", l).await;
    }
    if !out.status.success() {
        bail!("mariadb client exited with {}", out.status);
    }
    Ok(())
}

/// `mariadb-binlog <args> | mariadb -uroot`
async fn pipe_binlog_replay(ctx: &JobCtx, binlog_args: &[String]) -> Result<()> {
    use std::process::Stdio;
    let mut reader = tokio::process::Command::new("mariadb-binlog").args(binlog_args).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
    let rout: Stdio = reader.stdout.take().context("binlog stdout")?.try_into()?;
    let applier = tokio::process::Command::new("mariadb").args(["--protocol=socket", "-uroot", "--binary-mode"]).stdin(rout).stderr(Stdio::piped()).output();
    let (applied, read) = tokio::join!(applier, reader.wait_with_output());
    let applied = applied?;
    let read = read?;
    for l in String::from_utf8_lossy(&read.stderr).lines().chain(String::from_utf8_lossy(&applied.stderr).lines()).take(50) {
        ctx.log_stream("err", l).await;
    }
    if !read.status.success() {
        bail!("mariadb-binlog exited with {}", read.status);
    }
    if !applied.status.success() {
        bail!("replaying binary logs failed ({})", applied.status);
    }
    ctx.log("Binary logs replayed").await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn binlog_keys() {
        assert_eq!(parse_binlog_key("mariadb-bin.000012__1797258842.zst.age"), Some(("mariadb-bin.000012".into(), 1797258842)));
        assert_eq!(parse_binlog_key("junk.txt"), None);
        assert!(binlog_seq("mariadb-bin.000010") > binlog_seq("mariadb-bin.000009"));
    }

    #[test]
    fn versions() {
        assert_eq!(major_minor("12.3.4-MariaDB-ubu2604-log"), "12.3");
        assert_eq!(major_minor("11.8.10"), "11.8");
    }

    #[test]
    fn users_filter() {
        let sql = "CREATE USER `app`@`%` IDENTIFIED BY PASSWORD '*AB';\nCREATE USER `root`@`localhost`;\nGRANT ALL ON *.* TO `mdbpanel_admin`@`localhost`;\nGRANT SELECT ON `shop`.* TO `app`@`%`;\n";
        let out = filter_users_sql(sql);
        assert!(out.contains("`app`@`%` IDENTIFIED"));
        assert!(out.contains("GRANT SELECT ON `shop`"));
        assert!(!out.contains("root"));
        assert!(!out.contains("mdbpanel_admin"));
    }
}
