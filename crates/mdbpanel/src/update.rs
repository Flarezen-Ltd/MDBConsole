//! Self-update from GitHub Releases: check the latest release, download the binary for
//! this architecture, verify its SHA-256, swap it in atomically and restart the service.

use crate::jobs::JobCtx;
use crate::state::AppState;
use anyhow::{anyhow, bail, Context, Result};
use futures::StreamExt;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::Write;

pub const JOB_KIND: &str = "panel.update";
pub const DEFAULT_REPO: &str = "Flarezen-Ltd/DB-Server-Manager";
const K_REPO: &str = "update.repo";
const K_TOKEN: &str = "update.token";

#[derive(Deserialize, Debug)]
struct Release {
    tag_name: String,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    published_at: Option<String>,
    #[serde(default)]
    assets: Vec<Asset>,
}

#[derive(Deserialize, Debug)]
struct Asset {
    name: String,
    url: String,
    browser_download_url: String,
}

#[derive(Serialize)]
pub struct UpdateInfo {
    pub current: String,
    pub repo: String,
    pub has_token: bool,
    pub latest: Option<String>,
    pub available: bool,
    pub notes: Option<String>,
    pub published_at: Option<String>,
    pub error: Option<String>,
}

pub fn api_base() -> String {
    std::env::var("MDBPANEL_UPDATE_API").unwrap_or_else(|_| "https://api.github.com".into())
}

pub async fn repo(st: &AppState) -> String {
    crate::db::get_setting(&st.db, K_REPO).await.ok().flatten().filter(|s| !s.is_empty()).unwrap_or_else(|| DEFAULT_REPO.into())
}

async fn token(st: &AppState) -> Option<String> {
    let enc = crate::db::get_setting(&st.db, K_TOKEN).await.ok().flatten().filter(|s| !s.is_empty())?;
    st.secrets.decrypt(&enc).ok()
}

pub async fn save_config(st: &AppState, repo: &str, token: Option<&str>) -> Result<()> {
    let repo = repo.trim();
    if !repo.is_empty() && !valid_repo(repo) {
        bail!("Repository must look like owner/name");
    }
    crate::db::set_setting(&st.db, K_REPO, repo).await?;
    if let Some(t) = token {
        let v = if t.is_empty() { String::new() } else { st.secrets.encrypt(t)? };
        crate::db::set_setting(&st.db, K_TOKEN, &v).await?;
    }
    Ok(())
}

pub fn valid_repo(r: &str) -> bool {
    let mut p = r.split('/');
    let ok = |s: &str| !s.is_empty() && !s.starts_with('.') && s.len() <= 100 && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'));
    matches!((p.next(), p.next(), p.next()), (Some(a), Some(b), None) if ok(a) && ok(b))
}

/// "v1.2.3" / "1.2.3-rc1" -> [1,2,3]; anything non-numeric sorts as 0.
pub fn parse_version(v: &str) -> Vec<u64> {
    v.trim_start_matches('v')
        .split(['-', '+'])
        .next()
        .unwrap_or("")
        .split('.')
        .map(|p| p.parse().unwrap_or(0))
        .collect()
}

pub fn is_newer(latest: &str, current: &str) -> bool {
    let (mut a, mut b) = (parse_version(latest), parse_version(current));
    let n = a.len().max(b.len());
    a.resize(n, 0);
    b.resize(n, 0);
    a > b
}

fn client(timeout_secs: u64) -> Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .user_agent(concat!("mdbpanel/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(std::time::Duration::from_secs(15))
        .timeout(std::time::Duration::from_secs(timeout_secs))
        .build()?)
}

async fn fetch_latest(st: &AppState) -> Result<Release> {
    let url = format!("{}/repos/{}/releases/latest", api_base(), repo(st).await);
    let mut req = client(20)?.get(&url).header("Accept", "application/vnd.github+json");
    if let Some(t) = token(st).await {
        req = req.bearer_auth(t);
    }
    let res = req.send().await.with_context(|| format!("contacting {url}"))?;
    match res.status().as_u16() {
        200 => Ok(res.json().await?),
        404 => bail!("No release found. If the repository is private, add an access token with read access to its contents."),
        401 | 403 => bail!("GitHub refused the request (token invalid or rate limit reached)"),
        s => bail!("GitHub answered HTTP {s}"),
    }
}

pub async fn check(st: &AppState) -> UpdateInfo {
    let current = env!("CARGO_PKG_VERSION").to_string();
    let mut info = UpdateInfo {
        current: current.clone(),
        repo: repo(st).await,
        has_token: token(st).await.is_some(),
        latest: None,
        available: false,
        notes: None,
        published_at: None,
        error: None,
    };
    match fetch_latest(st).await {
        Ok(r) => {
            info.available = is_newer(&r.tag_name, &current);
            info.latest = Some(r.tag_name.trim_start_matches('v').to_string());
            info.notes = r.body.filter(|b| !b.trim().is_empty());
            info.published_at = r.published_at;
        }
        Err(e) => info.error = Some(format!("{e:#}")),
    }
    info
}

fn arch_suffix() -> Result<&'static str> {
    match std::env::consts::ARCH {
        "x86_64" => Ok("x86_64"),
        "aarch64" => Ok("aarch64"),
        a => bail!("unsupported architecture {a}"),
    }
}

async fn download(st: &AppState, asset: &Asset, with_progress: Option<(&JobCtx, i64, i64)>, dest: &std::path::Path) -> Result<String> {
    // Private repos need the API asset URL + octet-stream; public ones use the plain URL.
    let tok = token(st).await;
    let mut req = client(900)?.get(if tok.is_some() { &asset.url } else { &asset.browser_download_url });
    if let Some(t) = &tok {
        req = req.bearer_auth(t).header("Accept", "application/octet-stream");
    }
    let res = req.send().await?.error_for_status().with_context(|| format!("downloading {}", asset.name))?;
    let total = res.content_length().unwrap_or(0);
    let mut file = std::fs::File::create(dest)?;
    let mut hasher = Sha256::new();
    let mut done = 0u64;
    let mut stream = res.bytes_stream();
    let mut last_pct = -1i64;
    while let Some(chunk) = stream.next().await {
        let chunk = chunk?;
        hasher.update(&chunk);
        file.write_all(&chunk)?;
        done += chunk.len() as u64;
        if let Some((ctx, from, to)) = with_progress {
            if total > 0 {
                let pct = from + (to - from) * done as i64 / total as i64;
                if pct != last_pct {
                    last_pct = pct;
                    ctx.progress(pct, None).await;
                }
            }
        }
    }
    file.flush()?;
    Ok(hex::encode(hasher.finalize()))
}

/// Download, verify and install the latest release. The caller restarts the service.
pub async fn apply(st: &AppState, ctx: &JobCtx) -> Result<()> {
    ctx.step(5, "Looking up the latest release").await;
    let rel = fetch_latest(st).await?;
    let current = env!("CARGO_PKG_VERSION");
    if !is_newer(&rel.tag_name, current) {
        bail!("Already up to date (installed {current}, latest {})", rel.tag_name);
    }
    let name = format!("mdbpanel-{}-linux", arch_suffix()?);
    let bin = rel.assets.iter().find(|a| a.name == name).ok_or_else(|| anyhow!("release {} has no asset named {name}", rel.tag_name))?;
    let sum = rel.assets.iter().find(|a| a.name == format!("{name}.sha256")).ok_or_else(|| anyhow!("release {} has no checksum file", rel.tag_name))?;

    let exe = std::env::current_exe().context("locating the running binary")?;
    let new_path = exe.with_extension("new");
    ctx.step(15, &format!("Downloading {} ({})", name, rel.tag_name)).await;
    let actual = download(st, bin, Some((ctx, 15, 75)), &new_path).await.inspect_err(|_| {
        let _ = std::fs::remove_file(&new_path);
    })?;

    let result = async {
        ctx.step(78, "Verifying checksum").await;
        let sum_path = exe.with_extension("sha256.tmp");
        download(st, sum, None, &sum_path).await?;
        let expected = std::fs::read_to_string(&sum_path)?.split_whitespace().next().unwrap_or("").to_lowercase();
        let _ = std::fs::remove_file(&sum_path);
        if expected.len() != 64 || expected != actual {
            bail!("Checksum mismatch — refusing to install (expected {expected}, got {actual})");
        }
        ctx.log("SHA-256 matches").await;

        ctx.step(85, "Checking the new binary runs").await;
        std::fs::set_permissions(&new_path, std::os::unix::fs::PermissionsExt::from_mode(0o755))?;
        let out = tokio::process::Command::new(&new_path).arg("--version").output().await.context("running the new binary")?;
        let ver = String::from_utf8_lossy(&out.stdout).to_string();
        if !out.status.success() || !ver.contains(rel.tag_name.trim_start_matches('v')) {
            bail!("The downloaded binary does not report version {} (got '{}')", rel.tag_name, ver.trim());
        }

        ctx.step(92, "Installing").await;
        let prev = exe.with_extension("prev");
        let _ = std::fs::remove_file(&prev);
        std::fs::copy(&exe, &prev).context("keeping the previous binary")?;
        std::fs::rename(&new_path, &exe).context("replacing the binary")?;
        ctx.log(&format!("Previous version kept at {} (restore with `mdbpanel rollback`)", prev.display())).await;
        Ok(())
    }
    .await;
    if result.is_err() {
        let _ = std::fs::remove_file(&new_path);
    }
    result?;
    ctx.step(98, "Restarting the panel in a few seconds").await;
    Ok(())
}

/// Swap the binary back to the one saved before the last update.
pub fn rollback() -> Result<()> {
    let exe = std::env::current_exe()?;
    let prev = exe.with_extension("prev");
    if !prev.exists() {
        bail!("no previous binary at {}", prev.display());
    }
    let tmp = exe.with_extension("rollback");
    std::fs::copy(&prev, &tmp)?;
    std::fs::rename(&tmp, &exe)?;
    Ok(())
}

pub fn restart_soon() {
    tokio::spawn(async {
        tokio::time::sleep(std::time::Duration::from_secs(4)).await;
        let _ = tokio::process::Command::new("systemctl").args(["restart", "mdbpanel"]).status().await;
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions() {
        assert!(is_newer("v1.0.1", "1.0.0"));
        assert!(is_newer("v1.10.0", "1.9.9"));
        assert!(is_newer("2.0", "1.9.9"));
        assert!(!is_newer("v1.0.0", "1.0.0"));
        assert!(!is_newer("v0.9.0", "1.0.0"));
        assert!(!is_newer("v1.0.0-rc1", "1.0.0"));
    }

    #[test]
    fn repos() {
        assert!(valid_repo("Flarezen-Ltd/DB-Server-Manager"));
        assert!(!valid_repo("no-slash"));
        assert!(!valid_repo("a/b/c"));
        assert!(!valid_repo("a/b c"));
        assert!(!valid_repo("../etc"));
    }
}
