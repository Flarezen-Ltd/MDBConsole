//! Long running background jobs (installs, backups, restores...).
//!
//! Every job has a row in `jobs`, its output lines go to `job_logs`, and live
//! events are fanned out to WebSocket subscribers through a broadcast channel.

use crate::util::now;
use anyhow::{bail, Result};
use serde::Serialize;
use sqlx::SqlitePool;
use std::collections::HashMap;
use std::future::Future;
use std::process::Stdio;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;
use tokio::sync::broadcast;

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct Job {
    pub id: String,
    pub kind: String,
    pub title: String,
    pub status: String,
    pub progress: i64,
    pub step: Option<String>,
    pub error: Option<String>,
    pub created_at: i64,
    pub started_at: Option<i64>,
    pub finished_at: Option<i64>,
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct LogLine {
    pub seq: i64,
    pub ts: i64,
    pub stream: String,
    pub line: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum JobEvent {
    Log(LogLine),
    Progress { progress: i64, step: Option<String> },
    Status { status: String, error: Option<String> },
}

#[derive(Clone)]
pub struct JobManager {
    db: SqlitePool,
    live: Arc<Mutex<HashMap<String, broadcast::Sender<JobEvent>>>>,
}

impl JobManager {
    pub async fn new(db: SqlitePool) -> Result<Self> {
        // Anything still "running" belongs to a previous process that died.
        sqlx::query("UPDATE jobs SET status = 'interrupted', finished_at = ? WHERE status IN ('queued','running')")
            .bind(now())
            .execute(&db)
            .await?;
        Ok(Self { db, live: Default::default() })
    }

    /// Returns the id of a running job of `kind`, if any.
    pub async fn running_of_kind(&self, kind: &str) -> Result<Option<String>> {
        Ok(sqlx::query_scalar("SELECT id FROM jobs WHERE kind = ? AND status IN ('queued','running') LIMIT 1")
            .bind(kind)
            .fetch_optional(&self.db)
            .await?)
    }

    /// Start a job. `exclusive` prevents two jobs of the same kind running at once.
    pub async fn spawn<F, Fut>(&self, kind: &str, title: &str, exclusive: bool, f: F) -> Result<String>
    where
        F: FnOnce(JobCtx) -> Fut + Send + 'static,
        Fut: Future<Output = Result<()>> + Send + 'static,
    {
        if exclusive {
            if let Some(id) = self.running_of_kind(kind).await? {
                bail!("A '{kind}' job is already running ({id})");
            }
        }
        let id = uuid::Uuid::new_v4().to_string();
        let ts = now();
        sqlx::query("INSERT INTO jobs(id, kind, title, status, progress, created_at, started_at) VALUES(?,?,?,'running',0,?,?)")
            .bind(&id)
            .bind(kind)
            .bind(title)
            .bind(ts)
            .bind(ts)
            .execute(&self.db)
            .await?;

        let (tx, _) = broadcast::channel(1024);
        self.live.lock().unwrap().insert(id.clone(), tx.clone());

        let ctx = JobCtx { id: id.clone(), db: self.db.clone(), tx, seq: Arc::new(AtomicI64::new(0)) };
        let mgr = self.clone();
        tokio::spawn(async move {
            let ctx2 = ctx.clone();
            let result = f(ctx).await;
            let (status, error) = match &result {
                Ok(()) => ("success", None),
                Err(e) => ("failed", Some(format!("{e:#}"))),
            };
            if let Some(err) = &error {
                ctx2.log_stream("err", &format!("ERROR: {err}")).await;
            } else {
                ctx2.progress(100, Some("Completed")).await;
            }
            let _ = sqlx::query("UPDATE jobs SET status = ?, error = ?, finished_at = ? WHERE id = ?")
                .bind(status)
                .bind(&error)
                .bind(now())
                .bind(&ctx2.id)
                .execute(&ctx2.db)
                .await;
            let _ = ctx2.tx.send(JobEvent::Status { status: status.into(), error });
            mgr.live.lock().unwrap().remove(&ctx2.id);
        });
        Ok(id)
    }

    pub fn subscribe(&self, id: &str) -> Option<broadcast::Receiver<JobEvent>> {
        self.live.lock().unwrap().get(id).map(|tx| tx.subscribe())
    }

    pub async fn get(&self, id: &str) -> Result<Option<Job>> {
        Ok(sqlx::query_as("SELECT * FROM jobs WHERE id = ?")
            .bind(id)
            .fetch_optional(&self.db)
            .await?)
    }

    pub async fn list(&self, limit: i64) -> Result<Vec<Job>> {
        Ok(sqlx::query_as("SELECT * FROM jobs ORDER BY created_at DESC LIMIT ?")
            .bind(limit)
            .fetch_all(&self.db)
            .await?)
    }

    pub async fn logs(&self, id: &str, after_seq: i64) -> Result<Vec<LogLine>> {
        Ok(sqlx::query_as("SELECT seq, ts, stream, line FROM job_logs WHERE job_id = ? AND seq > ? ORDER BY seq")
            .bind(id)
            .bind(after_seq)
            .fetch_all(&self.db)
            .await?)
    }
}

/// Handle passed to job bodies for reporting progress and running commands.
#[derive(Clone)]
pub struct JobCtx {
    pub id: String,
    db: SqlitePool,
    tx: broadcast::Sender<JobEvent>,
    seq: Arc<AtomicI64>,
}

impl JobCtx {
    pub async fn log(&self, line: &str) {
        self.log_stream("info", line).await
    }

    pub async fn log_stream(&self, stream: &str, line: &str) {
        let seq = self.seq.fetch_add(1, Ordering::SeqCst) + 1;
        let entry = LogLine { seq, ts: now(), stream: stream.into(), line: line.into() };
        let _ = sqlx::query("INSERT INTO job_logs(job_id, seq, ts, stream, line) VALUES(?,?,?,?,?)")
            .bind(&self.id)
            .bind(entry.seq)
            .bind(entry.ts)
            .bind(&entry.stream)
            .bind(&entry.line)
            .execute(&self.db)
            .await;
        let _ = self.tx.send(JobEvent::Log(entry));
    }

    pub async fn progress(&self, progress: i64, step: Option<&str>) {
        let progress = progress.clamp(0, 100);
        let _ = sqlx::query("UPDATE jobs SET progress = ?, step = COALESCE(?, step) WHERE id = ?")
            .bind(progress)
            .bind(step)
            .bind(&self.id)
            .execute(&self.db)
            .await;
        let _ = self.tx.send(JobEvent::Progress { progress, step: step.map(Into::into) });
    }

    /// Set progress + step and log the step name.
    pub async fn step(&self, progress: i64, step: &str) {
        self.progress(progress, Some(step)).await;
        self.log(&format!("==> {step}")).await;
    }

    /// Run a command (no shell), streaming stdout/stderr lines into the job log.
    /// Fails if the exit status is non-zero.
    pub async fn run(&self, program: &str, args: &[&str]) -> Result<()> {
        self.run_env(program, args, &[]).await
    }

    pub async fn run_env(&self, program: &str, args: &[&str], env: &[(&str, &str)]) -> Result<()> {
        self.run_full(program, args, env, None).await
    }

    /// Run with `input` piped to stdin. The input itself is never logged
    /// (it may contain passwords).
    pub async fn run_stdin(&self, program: &str, args: &[&str], input: &str) -> Result<()> {
        self.run_full(program, args, &[], Some(input)).await
    }

    async fn run_full(&self, program: &str, args: &[&str], env: &[(&str, &str)], input: Option<&str>) -> Result<()> {
        use tokio::io::AsyncWriteExt;
        self.log(&format!("$ {} {}", program, args.join(" "))).await;
        let mut cmd = Command::new(program);
        cmd.args(args)
            .stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        for (k, v) in env {
            cmd.env(k, v);
        }
        let mut child = cmd.spawn().map_err(|e| anyhow::anyhow!("failed to start {program}: {e}"))?;
        if let (Some(data), Some(mut stdin)) = (input, child.stdin.take()) {
            stdin.write_all(data.as_bytes()).await?;
            drop(stdin);
        }
        let stdout = child.stdout.take().unwrap();
        let stderr = child.stderr.take().unwrap();

        let c1 = self.clone();
        let out = tokio::spawn(async move {
            let mut lines = BufReader::new(stdout).lines();
            while let Ok(Some(l)) = lines.next_line().await {
                c1.log_stream("out", &l).await;
            }
        });
        let c2 = self.clone();
        let err = tokio::spawn(async move {
            let mut lines = BufReader::new(stderr).lines();
            while let Ok(Some(l)) = lines.next_line().await {
                c2.log_stream("err", &l).await;
            }
        });
        let status = child.wait().await?;
        let _ = out.await;
        let _ = err.await;
        if !status.success() {
            bail!("{program} exited with {status}");
        }
        Ok(())
    }
}
