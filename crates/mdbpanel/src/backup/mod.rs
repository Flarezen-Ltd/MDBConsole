//! Encrypted backups to S3: full physical (mariadb-backup), full logical
//! (mariadb-dump per database) and incremental binary-log shipping.
//!
//! Layout under `<bucket>/<prefix>mdbpanel/v1/<server-id>/`:
//! ```text
//! server.json                                   plain: server id, hostname, key id
//! full/<UTC>-<kind>-<id>/manifest.json.age      encrypted manifest
//! full/<UTC>-<kind>-<id>/data.mbstream.zst.age  physical
//! full/<UTC>-<kind>-<id>/db-<name>.sql.zst.age  logical (+ users.sql.zst.age)
//! binlog/<file>__<end-ts>.zst.age               incremental
//! ```

pub mod destinations;
pub mod keys;
pub mod pipeline;
pub mod restore;
pub mod s3;
pub mod schedules;

use crate::jobs::{JobCtx, JobManager};
use crate::mariadb::MariaDb;
use crate::secrets::Secrets;
use crate::util::now;
use anyhow::{bail, Context, Result};
use destinations::Destination;
use pipeline::{stream_to_s3, Source};
use serde::{Deserialize, Serialize};
use sqlx::{Row, SqlitePool};
use std::path::{Path, PathBuf};

pub const FORMAT: &str = "mdbpanel-backup/1";
const K_SERVER_ID: &str = "server.uuid";
const K_RECIPIENT: &str = "backup.recipient";
const K_IDENTITY: &str = "backup.identity_enc";
const SYSTEM_DBS: &[&str] = &["mysql", "information_schema", "performance_schema", "sys"];

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Physical,
    Logical,
    Binlog,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Physical => "physical",
            Self::Logical => "logical",
            Self::Binlog => "binlog",
        }
    }
    pub fn parse(s: &str) -> Result<Self> {
        Ok(match s {
            "physical" => Self::Physical,
            "logical" => Self::Logical,
            "binlog" => Self::Binlog,
            _ => bail!("unknown backup kind '{s}'"),
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ObjectEntry {
    pub key: String,
    pub role: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub database: Option<String>,
    pub raw_bytes: u64,
    pub stored_bytes: u64,
    pub sha256: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BinlogPos {
    pub file: String,
    pub position: u64,
    pub gtid: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Manifest {
    pub format: String,
    pub id: String,
    pub kind: Kind,
    pub server_id: String,
    pub hostname: String,
    pub mariadb_version: String,
    pub key_id: String,
    pub started_at: i64,
    pub finished_at: i64,
    pub databases: Vec<String>,
    /// Position at the start of the backup (logical) or end (physical; the
    /// exact point is inside the stream's mariadb_backup_binlog_info).
    pub binlog: Option<BinlogPos>,
    pub objects: Vec<ObjectEntry>,
    pub panel_version: String,
}

#[derive(Debug, Serialize)]
pub struct KeyStatus {
    pub configured: bool,
    pub key_id: Option<String>,
    pub recipient: Option<String>,
    pub server_id: String,
}

#[derive(Clone)]
pub struct Backups {
    pub db: SqlitePool,
    pub mdb: MariaDb,
    pub secrets: Secrets,
    pub jobs: JobManager,
    tmp_dir: PathBuf,
}

fn utc_stamp(ts: i64) -> String {
    chrono::DateTime::from_timestamp(ts, 0).map(|d| d.format("%Y%m%dT%H%M%SZ").to_string()).unwrap_or_default()
}

/// Owner-only temp cnf so passwords never appear in `ps`.
struct CredFile(PathBuf);
impl CredFile {
    fn new(dir: &Path, user: &str, pass: &str, socket: &str) -> Result<Self> {
        std::fs::create_dir_all(dir)?;
        crate::config::set_mode(dir, 0o700);
        let p = dir.join(format!("cred-{}.cnf", crate::util::random_token::<6>()));
        let body = format!("[client]\nuser={user}\npassword=\"{pass}\"\nsocket={socket}\n\n[mariadb-backup]\nuser={user}\npassword=\"{pass}\"\nsocket={socket}\n");
        let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(&p)?;
        crate::config::set_mode(&p, 0o600);
        std::io::Write::write_all(&mut f, body.as_bytes())?;
        Ok(Self(p))
    }
    fn arg(&self) -> String {
        format!("--defaults-extra-file={}", self.0.display())
    }
}
impl Drop for CredFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

impl Backups {
    pub fn new(db: SqlitePool, mdb: MariaDb, secrets: Secrets, jobs: JobManager, data_dir: &Path) -> Self {
        Self { db, mdb, secrets, jobs, tmp_dir: data_dir.join("tmp") }
    }

    async fn setting(&self, k: &str) -> Option<String> {
        crate::db::get_setting(&self.db, k).await.ok().flatten()
    }

    pub async fn server_id(&self) -> Result<String> {
        if let Some(id) = self.setting(K_SERVER_ID).await {
            return Ok(id);
        }
        let id = uuid::Uuid::new_v4().to_string();
        crate::db::set_setting(&self.db, K_SERVER_ID, &id).await?;
        Ok(id)
    }

    pub async fn key_status(&self) -> Result<KeyStatus> {
        let recipient = self.setting(K_RECIPIENT).await;
        Ok(KeyStatus {
            configured: recipient.is_some(),
            key_id: recipient.as_deref().map(keys::key_id),
            recipient,
            server_id: self.server_id().await?,
        })
    }

    /// Generate a new recovery key. Returns the secret (shown once).
    pub async fn generate_key(&self) -> Result<String> {
        if self.setting(K_RECIPIENT).await.is_some() {
            bail!("A recovery key is already configured");
        }
        let (secret, public) = keys::generate();
        self.store_key(&secret, &public).await?;
        Ok(secret)
    }

    /// Use an existing recovery key (e.g. continuing backups after a migration).
    pub async fn import_key(&self, secret: &str) -> Result<()> {
        if self.setting(K_RECIPIENT).await.is_some() {
            bail!("A recovery key is already configured");
        }
        let id = keys::parse_identity(secret)?;
        self.store_key(secret.trim(), &id.to_public().to_string()).await
    }

    async fn store_key(&self, secret: &str, public: &str) -> Result<()> {
        crate::db::set_setting(&self.db, K_IDENTITY, &self.secrets.encrypt(secret)?).await?;
        crate::db::set_setting(&self.db, K_RECIPIENT, public).await
    }

    pub async fn identity(&self) -> Result<age::pq::Identity> {
        let enc = self.setting(K_IDENTITY).await.context("No recovery key configured")?;
        keys::parse_identity(&self.secrets.decrypt(&enc)?)
    }

    async fn recipient(&self) -> Result<String> {
        self.setting(K_RECIPIENT).await.context("Set up the backup recovery key first")
    }

    /// `<prefix>mdbpanel/v1/<server-id>/`
    pub async fn root(&self, dest: &Destination) -> Result<String> {
        Ok(format!("{}mdbpanel/v1/{}/", dest.prefix, self.server_id().await?))
    }

    async fn write_server_json(&self, s3: &s3::S3, root: &str, recipient: &str) -> Result<()> {
        let info = serde_json::json!({
            "format": FORMAT,
            "server_id": self.server_id().await?,
            "hostname": sysinfo::System::host_name().unwrap_or_default(),
            "key_id": keys::key_id(recipient),
            "panel_version": env!("CARGO_PKG_VERSION"),
            "updated_at": now(),
        });
        s3.put(&format!("{root}server.json"), serde_json::to_vec_pretty(&info)?).await
    }

    async fn binlog_position(&self) -> Option<BinlogPos> {
        let pool = self.mdb.pool().await.ok()?;
        let row = sqlx::query("SHOW MASTER STATUS").fetch_optional(&pool).await.ok()??;
        let gtid: String = sqlx::query_scalar("SELECT @@GLOBAL.gtid_binlog_pos").fetch_one(&pool).await.unwrap_or_default();
        Some(BinlogPos {
            file: row.try_get::<String, _>(0).ok()?,
            position: row.try_get::<u64, _>(1).or_else(|_| row.try_get::<i64, _>(1).map(|v| v as u64)).unwrap_or(0),
            gtid,
        })
    }

    async fn user_databases(&self) -> Result<Vec<String>> {
        let pool = self.mdb.pool().await?;
        let dbs: Vec<String> = sqlx::query_scalar("SELECT SCHEMA_NAME FROM information_schema.SCHEMATA ORDER BY SCHEMA_NAME").fetch_all(&pool).await?;
        Ok(dbs.into_iter().filter(|d| !SYSTEM_DBS.contains(&d.as_str())).collect())
    }

    async fn mariadb_version(&self) -> String {
        match self.mdb.pool().await {
            Ok(p) => sqlx::query_scalar("SELECT VERSION()").fetch_one(&p).await.unwrap_or_default(),
            Err(_) => String::new(),
        }
    }

    // ------------------------------------------------------------ full backups

    /// Job body for a full (physical or logical) backup.
    pub async fn run_full(&self, ctx: JobCtx, dest_id: i64, kind: Kind, schedule_id: Option<i64>, only_dbs: Option<Vec<String>>) -> Result<()> {
        let recipient = self.recipient().await?;
        let dest = destinations::get(&self.db, dest_id).await?;
        let s3 = dest.client(&self.secrets)?;
        let root = self.root(&dest).await?;
        let started = now();
        let id = uuid::Uuid::new_v4().simple().to_string()[..12].to_string();
        let prefix = format!("{root}full/{}-{}-{id}/", utc_stamp(started), kind.as_str());
        sqlx::query("INSERT INTO backups(id, schedule_id, destination_id, kind, status, started_at, object_prefix, job_id) VALUES(?,?,?,?, 'running', ?,?,?)")
            .bind(&id)
            .bind(schedule_id)
            .bind(dest_id)
            .bind(kind.as_str())
            .bind(started)
            .bind(&prefix)
            .bind(&ctx.id)
            .execute(&self.db)
            .await?;

        let result = self.run_full_inner(&ctx, &s3, &root, &prefix, &id, kind, &recipient, started, only_dbs).await;
        match result {
            Ok(manifest) => {
                let size: u64 = manifest.objects.iter().map(|o| o.stored_bytes).sum();
                sqlx::query("UPDATE backups SET status='success', finished_at=?, size_bytes=?, manifest=? WHERE id=?")
                    .bind(now())
                    .bind(size as i64)
                    .bind(serde_json::to_string(&manifest)?)
                    .bind(&id)
                    .execute(&self.db)
                    .await?;
                if let Some(sid) = schedule_id {
                    ctx.step(96, "Applying retention policy").await;
                    if let Err(e) = self.apply_retention(&ctx, sid).await {
                        ctx.log_stream("err", &format!("Retention failed (backup itself is fine): {e:#}")).await;
                    }
                }
                Ok(())
            }
            Err(e) => {
                sqlx::query("UPDATE backups SET status='failed', finished_at=?, error=? WHERE id=?")
                    .bind(now())
                    .bind(format!("{e:#}"))
                    .bind(&id)
                    .execute(&self.db)
                    .await?;
                // Best effort: remove partial objects.
                if let Ok(objs) = s3.list(&prefix).await {
                    for o in objs {
                        let _ = s3.delete(&o.key).await;
                    }
                }
                Err(e)
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn run_full_inner(
        &self,
        ctx: &JobCtx,
        s3: &s3::S3,
        root: &str,
        prefix: &str,
        id: &str,
        kind: Kind,
        recipient: &str,
        started: i64,
        only_dbs: Option<Vec<String>>,
    ) -> Result<Manifest> {
        let (user, pass, socket) = self.mdb.admin_credentials()?;
        let cred = CredFile::new(&self.tmp_dir, &user, &pass, &socket)?;
        ctx.step(5, "Checking destination").await;
        self.write_server_json(s3, root, recipient).await.context("writing server.json — check bucket permissions")?;
        let version = self.mariadb_version().await;
        let all_dbs = self.user_databases().await?;
        let mut objects = Vec::new();
        let binlog;
        let databases;

        match kind {
            Kind::Physical => {
                databases = all_dbs;
                ctx.step(10, "Streaming mariadb-backup").await;
                let target = self.tmp_dir.join(format!("mbk-{id}"));
                std::fs::create_dir_all(&target)?;
                let args = vec![cred.arg(), "--backup".into(), "--stream=mbstream".into(), format!("--target-dir={}", target.display()), "--parallel=2".into()];
                let r = stream_to_s3(ctx, s3, &format!("{prefix}data.mbstream.zst.age"), recipient, Source::Command { program: "mariadb-backup".into(), args }, "mariadb-backup").await;
                let _ = std::fs::remove_dir_all(&target);
                let up = r?;
                objects.push(ObjectEntry { key: up.key, role: "mbstream".into(), database: None, raw_bytes: up.raw_bytes, stored_bytes: up.stored_bytes, sha256: up.sha256 });
                binlog = self.binlog_position().await;
            }
            Kind::Logical => {
                databases = match only_dbs {
                    Some(sel) if !sel.is_empty() => {
                        for d in &sel {
                            if !all_dbs.contains(d) {
                                bail!("Database '{d}' does not exist");
                            }
                        }
                        sel
                    }
                    _ => all_dbs,
                };
                binlog = self.binlog_position().await;
                let n = databases.len().max(1);
                for (i, db) in databases.iter().enumerate() {
                    ctx.step(10 + (80 * i / n) as i64, &format!("Dumping {db} ({}/{n})", i + 1)).await;
                    let args = vec![
                        cred.arg(), "--single-transaction".into(), "--quick".into(), "--routines".into(), "--triggers".into(), "--events".into(),
                        "--hex-blob".into(), "--default-character-set=utf8mb4".into(), "--add-drop-database".into(), "--databases".into(), db.clone(),
                    ];
                    let up = stream_to_s3(ctx, s3, &format!("{prefix}db-{db}.sql.zst.age"), recipient, Source::Command { program: "mariadb-dump".into(), args }, db).await?;
                    objects.push(ObjectEntry { key: up.key, role: "database".into(), database: Some(db.clone()), raw_bytes: up.raw_bytes, stored_bytes: up.stored_bytes, sha256: up.sha256 });
                }
                ctx.step(90, "Dumping users and grants").await;
                let args = vec![cred.arg(), "--system=users".into(), "--insert-ignore".into()];
                let up = stream_to_s3(ctx, s3, &format!("{prefix}users.sql.zst.age"), recipient, Source::Command { program: "mariadb-dump".into(), args }, "users").await?;
                objects.push(ObjectEntry { key: up.key, role: "users".into(), database: None, raw_bytes: up.raw_bytes, stored_bytes: up.stored_bytes, sha256: up.sha256 });
            }
            Kind::Binlog => bail!("use run_binlog for binlog backups"),
        }

        ctx.step(94, "Writing encrypted manifest").await;
        let manifest = Manifest {
            format: FORMAT.into(),
            id: id.into(),
            kind,
            server_id: self.server_id().await?,
            hostname: sysinfo::System::host_name().unwrap_or_default(),
            mariadb_version: version,
            key_id: keys::key_id(recipient),
            started_at: started,
            finished_at: now(),
            databases,
            binlog,
            objects,
            panel_version: env!("CARGO_PKG_VERSION").into(),
        };
        let rcpt = keys::parse_recipient(recipient)?;
        s3.put(&format!("{prefix}manifest.json.age"), keys::encrypt_bytes(&rcpt, &serde_json::to_vec_pretty(&manifest)?)?).await?;
        let total: u64 = manifest.objects.iter().map(|o| o.stored_bytes).sum();
        ctx.log(&format!("Backup {} complete: {} object(s), {:.1} MiB stored", manifest.id, manifest.objects.len(), total as f64 / 1048576.0)).await;
        Ok(manifest)
    }

    // ------------------------------------------------------------ binlog shipping

    /// Rotate the binary log and upload every closed file not yet shipped.
    pub async fn run_binlog(&self, ctx: JobCtx, dest_id: i64) -> Result<()> {
        let recipient = self.recipient().await?;
        let dest = destinations::get(&self.db, dest_id).await?;
        let s3 = dest.client(&self.secrets)?;
        let root = self.root(&dest).await?;
        let pool = self.mdb.pool().await?;
        let log_bin: i64 = sqlx::query_scalar("SELECT @@log_bin").fetch_one(&pool).await?;
        if log_bin != 1 {
            bail!("Binary logging is disabled — enable log_bin to use incremental backups");
        }
        let basename: String = sqlx::query_scalar("SELECT @@log_bin_basename").fetch_one(&pool).await?;
        let dir = Path::new(&basename).parent().map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from("/var/lib/mysql"));

        ctx.step(5, "Rotating binary log").await;
        sqlx::query("FLUSH BINARY LOGS").execute(&pool).await?;
        let rows = sqlx::query("SHOW BINARY LOGS").fetch_all(&pool).await?;
        let mut files: Vec<String> = rows.iter().filter_map(|r| r.try_get::<String, _>(0).ok()).collect();
        files.pop(); // the newly opened, still-active file
        let done: Vec<String> = sqlx::query_scalar("SELECT name FROM binlog_uploads WHERE destination_id = ?").bind(dest_id).fetch_all(&self.db).await?;
        let todo: Vec<String> = files.into_iter().filter(|f| !done.contains(f)).collect();
        if todo.is_empty() {
            ctx.log("No new binary logs to upload").await;
            return Ok(());
        }
        self.write_server_json(&s3, &root, &recipient).await?;
        let mut prev_end: Option<i64> = sqlx::query_scalar("SELECT MAX(end_ts) FROM binlog_uploads WHERE destination_id = ?").bind(dest_id).fetch_one(&self.db).await?;
        let n = todo.len();
        for (i, name) in todo.iter().enumerate() {
            ctx.step(10 + (85 * i / n) as i64, &format!("Uploading {name} ({}/{n})", i + 1)).await;
            let path = dir.join(name);
            let meta = std::fs::metadata(&path).with_context(|| format!("{} not found (purged already?)", path.display()))?;
            let end_ts = meta.modified().ok().and_then(|m| m.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs() as i64).unwrap_or_else(now);
            let key = format!("{root}binlog/{name}__{end_ts}.zst.age");
            let up = stream_to_s3(&ctx, &s3, &key, &recipient, Source::File(path), name).await?;
            sqlx::query("INSERT OR REPLACE INTO binlog_uploads(destination_id, name, size_bytes, start_ts, end_ts, object_key, uploaded_at) VALUES(?,?,?,?,?,?,?)")
                .bind(dest_id)
                .bind(name)
                .bind(up.stored_bytes as i64)
                .bind(prev_end)
                .bind(end_ts)
                .bind(&up.key)
                .bind(now())
                .execute(&self.db)
                .await?;
            prev_end = Some(end_ts);
        }
        ctx.log(&format!("Shipped {n} binary log file(s)")).await;
        Ok(())
    }

    // ------------------------------------------------------------ retention

    async fn delete_prefix(&self, s3: &s3::S3, prefix: &str) -> Result<usize> {
        let objs = s3.list(prefix).await?;
        for o in &objs {
            s3.delete(&o.key).await?;
        }
        Ok(objs.len())
    }

    pub async fn delete_backup(&self, id: &str) -> Result<()> {
        let row: Option<(i64, String)> = sqlx::query_as("SELECT destination_id, object_prefix FROM backups WHERE id = ?").bind(id).fetch_optional(&self.db).await?;
        let (dest_id, prefix) = row.context("Backup not found")?;
        let dest = destinations::get(&self.db, dest_id).await?;
        self.delete_prefix(&dest.client(&self.secrets)?, &prefix).await?;
        sqlx::query("UPDATE backups SET status='deleted' WHERE id = ?").bind(id).execute(&self.db).await?;
        Ok(())
    }

    async fn apply_retention(&self, ctx: &JobCtx, schedule_id: i64) -> Result<()> {
        let s = schedules::get(&self.db, schedule_id).await?;
        let rows: Vec<(String, i64)> = sqlx::query_as(
            "SELECT id, started_at FROM backups WHERE schedule_id = ? AND status = 'success' ORDER BY started_at DESC",
        )
        .bind(schedule_id)
        .fetch_all(&self.db)
        .await?;
        let cutoff = if s.keep_days > 0 { now() - s.keep_days * 86400 } else { i64::MIN };
        // Always keep the newest backup regardless of policy.
        let expired: Vec<&(String, i64)> = rows
            .iter()
            .enumerate()
            .skip(1)
            .filter(|(i, (_, ts))| (s.keep_count > 0 && *i as i64 >= s.keep_count) || *ts < cutoff)
            .map(|(_, r)| r)
            .collect();
        for (id, _) in &expired {
            self.delete_backup(id).await?;
            ctx.log(&format!("  removed expired backup {id}")).await;
        }
        if !expired.is_empty() {
            self.prune_binlogs(ctx, s.destination_id).await?;
        }
        Ok(())
    }

    /// Binlogs older than the oldest remaining physical backup can't be used
    /// for point-in-time restore any more.
    async fn prune_binlogs(&self, ctx: &JobCtx, dest_id: i64) -> Result<()> {
        let oldest: Option<i64> = sqlx::query_scalar("SELECT MIN(started_at) FROM backups WHERE destination_id = ? AND kind = 'physical' AND status = 'success'")
            .bind(dest_id)
            .fetch_one(&self.db)
            .await?;
        let Some(oldest) = oldest else { return Ok(()) };
        let stale: Vec<(String, String)> = sqlx::query_as("SELECT name, object_key FROM binlog_uploads WHERE destination_id = ? AND end_ts < ? AND pruned = 0")
            .bind(dest_id)
            .bind(oldest - 3600)
            .fetch_all(&self.db)
            .await?;
        if stale.is_empty() {
            return Ok(());
        }
        let s3 = destinations::get(&self.db, dest_id).await?.client(&self.secrets)?;
        for (name, key) in &stale {
            s3.delete(key).await?;
            // Keep the row (marked pruned) so the file is never shipped again.
            sqlx::query("UPDATE binlog_uploads SET pruned = 1 WHERE destination_id = ? AND name = ?").bind(dest_id).bind(name).execute(&self.db).await?;
        }
        ctx.log(&format!("  pruned {} binary log(s) older than the oldest full backup", stale.len())).await;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stamps_and_kinds() {
        assert_eq!(utc_stamp(1797249573), "20261214T115933Z");
        assert_eq!(Kind::parse("logical").unwrap(), Kind::Logical);
        assert!(Kind::parse("x").is_err());
    }
}

// ------------------------------------------------------------ verification

struct HashingReader<R> {
    inner: R,
    hasher: sha2::Sha256,
    n: u64,
}

impl<R: std::io::Read> std::io::Read for HashingReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buf)?;
        sha2::Digest::update(&mut self.hasher, &buf[..n]);
        self.n += n as u64;
        Ok(n)
    }
}

impl Backups {
    /// Download every object of a backup, check its SHA-256, decrypt and
    /// decompress it fully, and compare the size with the manifest.
    pub async fn verify(&self, ctx: JobCtx, backup_id: String) -> Result<()> {
        let row: Option<(i64, String, Option<String>)> = sqlx::query_as("SELECT destination_id, object_prefix, manifest FROM backups WHERE id = ? AND status = 'success'")
            .bind(&backup_id)
            .fetch_optional(&self.db)
            .await?;
        let (dest_id, prefix, local) = row.context("Backup not found or not successful")?;
        let dest = destinations::get(&self.db, dest_id).await?;
        let s3 = dest.client(&self.secrets)?;
        let identity = self.identity().await?;

        ctx.step(5, "Decrypting manifest from storage").await;
        let blob = s3.get(&format!("{prefix}manifest.json.age")).await?;
        let manifest: Manifest = serde_json::from_slice(&keys::decrypt_bytes(&identity, &blob).context("manifest cannot be decrypted with the configured key")?)?;
        if let Some(local) = local {
            let l: Manifest = serde_json::from_str(&local)?;
            if l.objects.len() != manifest.objects.len() {
                bail!("manifest in storage differs from the local record");
            }
        }
        let n = manifest.objects.len().max(1);
        for (i, o) in manifest.objects.iter().enumerate() {
            ctx.step(10 + (85 * i / n) as i64, &format!("Verifying {} ({}/{n})", o.key.rsplit('/').next().unwrap_or(&o.key), i + 1)).await;
            // Stream: download → sha256 → age decrypt → zstd → count. Constant memory.
            let resp = s3.get_stream(&o.key).await?;
            let stream = futures::TryStreamExt::map_err(resp.bytes_stream(), std::io::Error::other);
            let reader = tokio_util::io::SyncIoBridge::new(tokio_util::io::StreamReader::new(stream));
            let id = identity.clone();
            let (decoded, stored, sha) = tokio::task::spawn_blocking(move || -> Result<(std::io::Result<u64>, u64, String)> {
                let mut hashing = HashingReader { inner: reader, hasher: <sha2::Sha256 as sha2::Digest>::new(), n: 0 };
                let decoded = (|| -> std::io::Result<u64> {
                    let dec = keys::decrypt_reader(&id, &mut hashing).map_err(std::io::Error::other)?;
                    let mut z = zstd::Decoder::new(dec)?;
                    std::io::copy(&mut z, &mut std::io::sink())
                })();
                // Drain the rest so the hash always covers the whole object.
                std::io::copy(&mut hashing, &mut std::io::sink())?;
                Ok((decoded, hashing.n, hex::encode(sha2::Digest::finalize(hashing.hasher))))
            })
            .await??;
            let name = o.key.rsplit('/').next().unwrap_or(&o.key).to_string();
            if sha != o.sha256 || stored != o.stored_bytes {
                bail!("{name}: checksum mismatch — the stored object was modified, replaced or truncated ({stored} bytes, expected {})", o.stored_bytes);
            }
            let raw = decoded.map_err(|e| anyhow::anyhow!("{name}: checksum is fine but the data cannot be decrypted/decompressed: {e}"))?;
            if raw != o.raw_bytes {
                bail!("{}: decompressed size {raw} != expected {}", o.key, o.raw_bytes);
            }
            ctx.log(&format!("  ✓ {} — sha256 ok, decrypted and decompressed {:.1} MiB", o.key.rsplit('/').next().unwrap_or(&o.key), raw as f64 / 1048576.0)).await;
        }
        ctx.log(&format!("Backup {backup_id} is intact and restorable with this recovery key")).await;
        Ok(())
    }
}
