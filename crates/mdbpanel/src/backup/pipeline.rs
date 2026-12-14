//! Streaming pipeline: source → zstd → age → 16 MiB parts → S3 multipart.

use super::keys;
use super::s3::S3;
use crate::jobs::JobCtx;
use anyhow::{anyhow, bail, Context, Result};
use sha2::{Digest, Sha256};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

pub const PART_SIZE: usize = 16 * 1024 * 1024;
const MAX_LOG_LINES: usize = 1500;

pub enum Source {
    /// Program + args; stdout is the data stream, stderr goes to the job log.
    Command { program: String, args: Vec<String> },
    File(PathBuf),
}

pub struct Uploaded {
    pub key: String,
    /// Bytes read from the source (before compression).
    pub raw_bytes: u64,
    /// Bytes stored in S3 (compressed + encrypted).
    pub stored_bytes: u64,
    pub sha256: String,
}

/// Sync `Write` that hands fixed-size chunks to the async uploader.
struct ChunkWriter {
    tx: mpsc::Sender<Vec<u8>>,
    buf: Vec<u8>,
}

impl ChunkWriter {
    fn send(&mut self) -> std::io::Result<()> {
        let chunk = std::mem::replace(&mut self.buf, Vec::with_capacity(PART_SIZE));
        self.tx.blocking_send(chunk).map_err(|_| std::io::Error::other("uploader stopped"))
    }
    fn finish(mut self) -> std::io::Result<()> {
        if !self.buf.is_empty() {
            self.send()?;
        }
        Ok(())
    }
}

impl Write for ChunkWriter {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        let room = PART_SIZE - self.buf.len();
        let n = room.min(data.len());
        self.buf.extend_from_slice(&data[..n]);
        if self.buf.len() == PART_SIZE {
            self.send()?;
        }
        Ok(n)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Consume chunks: one PUT for small objects, multipart otherwise.
async fn upload(s3: S3, key: String, mut rx: mpsc::Receiver<Vec<u8>>) -> Result<(u64, String)> {
    let mut hasher = Sha256::new();
    let mut total = 0u64;
    let Some(first) = rx.recv().await else {
        // Empty stream still produces a valid (empty) object.
        s3.put(&key, vec![]).await?;
        return Ok((0, hex::encode(hasher.finalize())));
    };
    let second = rx.recv().await;
    if second.is_none() && first.len() < PART_SIZE {
        hasher.update(&first);
        total += first.len() as u64;
        s3.put(&key, first).await?;
        return Ok((total, hex::encode(hasher.finalize())));
    }
    let upload_id = s3.multipart_start(&key).await?;
    let result: Result<Vec<String>> = async {
        let mut etags = Vec::new();
        let mut next = Some(first);
        let mut pending = second;
        while let Some(chunk) = next.take() {
            hasher.update(&chunk);
            total += chunk.len() as u64;
            etags.push(s3.multipart_part(&key, &upload_id, etags.len() as u32 + 1, chunk).await?);
            next = match pending.take() {
                Some(c) => Some(c),
                None => rx.recv().await,
            };
        }
        Ok(etags)
    }
    .await;
    match result {
        Ok(etags) => {
            s3.multipart_complete(&key, &upload_id, &etags).await?;
            Ok((total, hex::encode(hasher.finalize())))
        }
        Err(e) => {
            s3.multipart_abort(&key, &upload_id).await;
            Err(e)
        }
    }
}

/// Run `source` through compression + encryption into `s3://key`, logging to the job.
pub async fn stream_to_s3(ctx: &JobCtx, s3: &S3, key: &str, recipient: &str, source: Source, label: &str) -> Result<Uploaded> {
    let recipient = keys::parse_recipient(recipient)?;
    let (tx, rx) = mpsc::channel::<Vec<u8>>(2);
    let uploader = tokio::spawn(upload(s3.clone(), key.to_string(), rx));
    let (log_tx, mut log_rx) = mpsc::unbounded_channel::<String>();
    let raw = Arc::new(AtomicU64::new(0));
    let raw2 = raw.clone();

    let worker = tokio::task::spawn_blocking(move || -> Result<()> {
        let writer = ChunkWriter { tx, buf: Vec::with_capacity(PART_SIZE) };
        let age_w = keys::encrypt_writer(&recipient, writer)?;
        let mut zw = zstd::Encoder::new(age_w, 3)?;
        let copy = |r: &mut dyn Read, w: &mut dyn Write| -> std::io::Result<()> {
            let mut buf = vec![0u8; 1 << 20];
            loop {
                let n = r.read(&mut buf)?;
                if n == 0 {
                    return Ok(());
                }
                w.write_all(&buf[..n])?;
                raw2.fetch_add(n as u64, Ordering::Relaxed);
            }
        };
        match source {
            Source::File(path) => {
                let mut f = std::fs::File::open(&path).with_context(|| format!("opening {}", path.display()))?;
                copy(&mut f, &mut zw)?;
            }
            Source::Command { program, args } => {
                let mut child = Command::new(&program)
                    .args(&args)
                    .stdin(Stdio::null())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .spawn()
                    .with_context(|| format!("starting {program}"))?;
                let stderr = child.stderr.take().unwrap();
                let ltx = log_tx.clone();
                let err_thread = std::thread::spawn(move || {
                    let mut lines = Vec::new();
                    for line in BufReader::new(stderr).lines().map_while(|l| l.ok()) {
                        let _ = ltx.send(line.clone());
                        lines.push(line);
                        if lines.len() > 50 {
                            lines.remove(0);
                        }
                    }
                    lines
                });
                let mut stdout = child.stdout.take().unwrap();
                let copied = copy(&mut stdout, &mut zw);
                let status = child.wait()?;
                let tail = err_thread.join().unwrap_or_default();
                copied?;
                if !status.success() {
                    let hint = tail.iter().rev().find(|l| l.contains("rror")).cloned().unwrap_or_default();
                    bail!("{program} exited with {status} {hint}");
                }
            }
        }
        let age_w = zw.finish()?;
        let writer = age_w.finish()?;
        writer.finish()?;
        Ok(())
    });

    // Forward stderr + progress while the worker runs.
    let started = Instant::now();
    let mut last_progress = Instant::now();
    let mut logged = 0usize;
    let mut worker = worker;
    let work_result = loop {
        tokio::select! {
            line = log_rx.recv() => {
                if let Some(l) = line {
                    if logged < MAX_LOG_LINES {
                        ctx.log_stream("out", &l).await;
                    } else if logged == MAX_LOG_LINES {
                        ctx.log("… further tool output suppressed").await;
                    }
                    logged += 1;
                }
            }
            res = &mut worker => break res,
            _ = tokio::time::sleep(Duration::from_secs(1)) => {}
        }
        if last_progress.elapsed() > Duration::from_secs(10) {
            last_progress = Instant::now();
            let mb = raw.load(Ordering::Relaxed) as f64 / 1048576.0;
            ctx.log(&format!("  {label}: {mb:.0} MiB read ({:.0} MiB/s)", mb / started.elapsed().as_secs_f64().max(1.0))).await;
        }
    };
    while let Ok(l) = log_rx.try_recv() {
        if logged < MAX_LOG_LINES {
            ctx.log_stream("out", &l).await;
            logged += 1;
        }
    }
    let upload_result = uploader.await.map_err(|e| anyhow!("uploader crashed: {e}"))?;
    work_result.map_err(|e| anyhow!("pipeline crashed: {e}"))??;
    let (stored, sha) = upload_result?;
    let raw_bytes = raw.load(Ordering::Relaxed);
    ctx.log(&format!(
        "  {label}: {:.1} MiB → {:.1} MiB stored in {:.0}s",
        raw_bytes as f64 / 1048576.0,
        stored as f64 / 1048576.0,
        started.elapsed().as_secs_f64()
    ))
    .await;
    Ok(Uploaded { key: key.to_string(), raw_bytes, stored_bytes: stored, sha256: sha })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chunk_writer_splits_on_part_size() {
        let (tx, mut rx) = mpsc::channel::<Vec<u8>>(8);
        let handle = std::thread::spawn(move || {
            let mut w = ChunkWriter { tx, buf: Vec::new() };
            w.write_all(&vec![7u8; PART_SIZE + 10]).unwrap();
            w.finish().unwrap();
        });
        handle.join().unwrap();
        let a = rx.blocking_recv().unwrap();
        let b = rx.blocking_recv().unwrap();
        assert_eq!(a.len(), PART_SIZE);
        assert_eq!(b.len(), 10);
        assert!(rx.blocking_recv().is_none());
    }
}

// ======================================================================== download

pub enum Sink {
    /// Write plaintext into this program's stdin.
    Command { program: String, args: Vec<String> },
    /// Write plaintext to a file (created/truncated).
    File(PathBuf),
}

pub struct Downloaded {
    pub raw_bytes: u64,
    pub stored_bytes: u64,
    pub sha256: String,
}

struct HashingReader<R> {
    inner: R,
    hasher: Sha256,
    n: u64,
}

impl<R: Read> Read for HashingReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.hasher.update(&buf[..n]);
        self.n += n as u64;
        Ok(n)
    }
}

/// S3 → sha256 → age decrypt → zstd decode → sink, streaming. Fails if the
/// object's checksum does not match `expected_sha` (when given).
pub async fn stream_from_s3(
    ctx: &JobCtx,
    s3: &S3,
    key: &str,
    identity: &age::pq::Identity,
    sink: Sink,
    expected_sha: Option<&str>,
    label: &str,
) -> Result<Downloaded> {
    let resp = s3.get_stream(key).await?;
    let stream = futures::TryStreamExt::map_err(resp.bytes_stream(), std::io::Error::other);
    let reader = tokio_util::io::SyncIoBridge::new(tokio_util::io::StreamReader::new(stream));
    let identity = identity.clone();
    let raw = Arc::new(AtomicU64::new(0));
    let raw2 = raw.clone();
    let (log_tx, mut log_rx) = mpsc::unbounded_channel::<String>();

    let worker = tokio::task::spawn_blocking(move || -> Result<(u64, String)> {
        let mut hashing = HashingReader { inner: reader, hasher: Sha256::new(), n: 0 };
        let copy = |r: &mut dyn Read, w: &mut dyn Write| -> std::io::Result<()> {
            let mut buf = vec![0u8; 1 << 20];
            loop {
                let n = r.read(&mut buf)?;
                if n == 0 {
                    return Ok(());
                }
                w.write_all(&buf[..n])?;
                raw2.fetch_add(n as u64, Ordering::Relaxed);
            }
        };
        {
            let dec = keys::decrypt_reader(&identity, &mut hashing).context("cannot decrypt — wrong recovery key?")?;
            let mut z = zstd::Decoder::new(dec)?;
            match sink {
                Sink::File(path) => {
                    let mut f = std::fs::File::create(&path).with_context(|| format!("creating {}", path.display()))?;
                    copy(&mut z, &mut f)?;
                    f.sync_all()?;
                }
                Sink::Command { program, args } => {
                    let mut child = Command::new(&program)
                        .args(&args)
                        .stdin(Stdio::piped())
                        .stdout(Stdio::piped())
                        .stderr(Stdio::piped())
                        .spawn()
                        .with_context(|| format!("starting {program}"))?;
                    let mut stdin = child.stdin.take().unwrap();
                    let (out, err) = (child.stdout.take().unwrap(), child.stderr.take().unwrap());
                    let t1 = { let l = log_tx.clone(); std::thread::spawn(move || for x in BufReader::new(out).lines().map_while(|x| x.ok()) { let _ = l.send(x); }) };
                    let t2 = { let l = log_tx.clone(); std::thread::spawn(move || for x in BufReader::new(err).lines().map_while(|x| x.ok()) { let _ = l.send(x); }) };
                    let copied = copy(&mut z, &mut stdin);
                    drop(stdin);
                    let status = child.wait()?;
                    let _ = (t1.join(), t2.join());
                    copied.with_context(|| format!("feeding {program}"))?;
                    if !status.success() {
                        bail!("{program} exited with {status}");
                    }
                }
            }
        }
        std::io::copy(&mut hashing, &mut std::io::sink())?;
        Ok((hashing.n, hex::encode(hashing.hasher.finalize())))
    });

    let started = Instant::now();
    let mut last = Instant::now();
    let mut worker = worker;
    let mut logged = 0usize;
    let res = loop {
        tokio::select! {
            l = log_rx.recv() => if let Some(l) = l { if logged < MAX_LOG_LINES { ctx.log_stream("out", &l).await; } logged += 1; },
            r = &mut worker => break r,
            _ = tokio::time::sleep(Duration::from_secs(1)) => {}
        }
        if last.elapsed() > Duration::from_secs(10) {
            last = Instant::now();
            let mb = raw.load(Ordering::Relaxed) as f64 / 1048576.0;
            ctx.log(&format!("  {label}: {mb:.0} MiB restored ({:.0} MiB/s)", mb / started.elapsed().as_secs_f64().max(1.0))).await;
        }
    };
    while let Ok(l) = log_rx.try_recv() {
        if logged < MAX_LOG_LINES {
            ctx.log_stream("out", &l).await;
            logged += 1;
        }
    }
    let (stored, sha) = res.map_err(|e| anyhow!("download crashed: {e}"))??;
    if let Some(exp) = expected_sha {
        if exp != sha {
            bail!("{label}: checksum mismatch — the stored object was modified or truncated");
        }
    }
    let raw_bytes = raw.load(Ordering::Relaxed);
    ctx.log(&format!("  {label}: {:.1} MiB downloaded → {:.1} MiB restored in {:.0}s", stored as f64 / 1048576.0, raw_bytes as f64 / 1048576.0, started.elapsed().as_secs_f64())).await;
    Ok(Downloaded { raw_bytes, stored_bytes: stored, sha256: sha })
}
