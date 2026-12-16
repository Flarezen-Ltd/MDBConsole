//! Importing data: SQL files (uploaded, scanned, loaded in the background) and other servers.

pub mod file;
pub mod reader;
pub mod remote;
pub mod sanitize;

use anyhow::{Context, Result};
use sanitize::{Config, Report, Sanitizer};
use std::collections::HashMap;
use std::io::{BufRead, Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

pub const JOB_KIND: &str = "import";
pub const SCAN_JOB_KIND: &str = "import.scan";

/// How much INSERT text goes into one transaction when batching is on.
pub const COMMIT_EVERY: usize = 32 * 1024 * 1024;

pub fn commit_every(batch: bool) -> usize {
    if batch { COMMIT_EVERY } else { 0 }
}

// ------------------------------------------------------------ cancelling a running import

type CancelMap = Mutex<HashMap<String, Arc<AtomicBool>>>;
static CANCELS: OnceLock<CancelMap> = OnceLock::new();

pub fn register_cancel(id: &str) -> Arc<AtomicBool> {
    let flag = Arc::new(AtomicBool::new(false));
    CANCELS.get_or_init(Default::default).lock().unwrap().insert(id.to_string(), flag.clone());
    flag
}

pub fn unregister_cancel(id: &str) {
    if let Some(m) = CANCELS.get() {
        m.lock().unwrap().remove(id);
    }
}

/// Ask a running import to stop. False when nothing with that id is running.
pub fn cancel(id: &str) -> bool {
    match CANCELS.get().and_then(|m| m.lock().unwrap().get(id).cloned()) {
        Some(f) => {
            f.store(true, Ordering::SeqCst);
            true
        }
        None => false,
    }
}

// ------------------------------------------------------------ SQL text → mariadb client

#[derive(Debug, Default)]
pub struct PipeResult {
    pub report: Report,
    pub bytes_in: u64,
    pub bytes_out: u64,
    /// Lines the client printed on stderr (errors), at most 300.
    pub errors: Vec<String>,
    pub client_ok: bool,
    pub cancelled: bool,
    /// The filter refused the input.
    pub violation: Option<String>,
}

/// Stream `input` through the SQL filter into a `mariadb` client started with `client_args`.
/// `header` is written first without a newline, so line numbers in error messages stay those of the input.
pub fn pipe_to_client(mut input: Box<dyn Read + Send>, cfg: Config, header: &str, client_args: &[String], cancel: Arc<AtomicBool>, text_bytes: Arc<AtomicU64>) -> Result<PipeResult> {
    let mut child = Command::new("mariadb").args(client_args).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn().context("starting the mariadb client")?;
    let mut stdin = child.stdin.take().context("client stdin")?;
    let stderr = child.stderr.take().context("client stderr")?;
    let errors: Arc<Mutex<Vec<String>>> = Default::default();
    let ecopy = errors.clone();
    let reader = std::thread::spawn(move || {
        for line in std::io::BufReader::new(stderr).lines().map_while(|l| l.ok()) {
            let mut e = ecopy.lock().unwrap();
            if e.len() < 300 {
                e.push(line);
            }
        }
    });

    let mut san = Sanitizer::new(cfg);
    let mut res = PipeResult::default();
    let mut buf = vec![0u8; 256 * 1024];
    let mut out = Vec::with_capacity(512 * 1024);
    let mut write = |stdin: &mut std::process::ChildStdin, data: &[u8], res: &mut PipeResult| -> bool {
        res.bytes_out += data.len() as u64;
        stdin.write_all(data).is_ok()
    };
    let mut alive = write(&mut stdin, header.as_bytes(), &mut res);
    while alive {
        if cancel.load(Ordering::SeqCst) {
            res.cancelled = true;
            break;
        }
        let n = match input.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) => {
                res.errors.push(format!("reading the input failed: {e}"));
                break;
            }
        };
        res.bytes_in += n as u64;
        text_bytes.store(res.bytes_in, Ordering::Relaxed);
        out.clear();
        if let Err(v) = san.feed(&buf[..n], &mut out) {
            res.violation = Some(v.0);
            break;
        }
        alive = write(&mut stdin, &out, &mut res);
    }
    if !alive {
        // the client stopped (an error ended it); its message is on stderr
    } else if res.violation.is_none() && !res.cancelled {
        out.clear();
        match san.finish(&mut out) {
            Ok(()) => {
                write(&mut stdin, &out, &mut res);
            }
            Err(v) => res.violation = Some(v.0),
        }
    }
    drop(stdin);
    if res.cancelled || res.violation.is_some() {
        let _ = child.kill();
    }
    let status = child.wait()?;
    let _ = reader.join();
    res.client_ok = status.success() && res.violation.is_none() && !res.cancelled;
    res.report = san.report().clone();
    res.errors.extend(errors.lock().unwrap().iter().cloned());
    Ok(res)
}

/// Arguments for `mariadb` that connect as root over the socket (the panel runs as root).
pub fn local_client_args(database: Option<&str>, force: bool) -> Vec<String> {
    let mut a: Vec<String> = ["--protocol=socket", "-uroot", "--binary-mode", "--default-character-set=utf8mb4", "--max-allowed-packet=1G"].iter().map(|s| s.to_string()).collect();
    if force {
        a.push("--force".into());
    }
    if let Some(d) = database {
        a.push(format!("--database={d}"));
    }
    a
}

/// Session settings sent before the dump, on one line so error line numbers are unchanged.
pub fn session_header(lenient: bool, write_binlog: bool, batch_commit: bool) -> String {
    let mut h = String::from("SET SESSION foreign_key_checks=0;SET SESSION unique_checks=0;SET SESSION wait_timeout=86400;");
    if batch_commit {
        h.push_str("SET SESSION autocommit=0;");
    }
    if lenient {
        h.push_str("SET SESSION sql_mode='NO_AUTO_VALUE_ON_ZERO,NO_ENGINE_SUBSTITUTION';");
    }
    if !write_binlog {
        h.push_str("SET SESSION sql_log_bin=0;");
    }
    h
}

/// The first "ERROR 1064 (42000) at line 12: …" line, for the summary.
pub fn first_error(errors: &[String]) -> Option<String> {
    errors.iter().find(|l| l.starts_with("ERROR")).cloned()
}

pub fn exists(p: &Path) -> bool {
    p.exists()
}
