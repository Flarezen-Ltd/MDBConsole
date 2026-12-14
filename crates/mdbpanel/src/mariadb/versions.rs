//! Available MariaDB versions: release list from the MariaDB REST API, each
//! probed against the official repository for *this* OS release.

use crate::osinfo::{OsFamily, OsInfo};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::Mutex;

const RELEASES_API: &str = "https://downloads.mariadb.org/rest-api/mariadb/";
pub const REPO_BASE: &str = "https://dlm.mariadb.com/repo/mariadb-server";
const CACHE_TTL: Duration = Duration::from_secs(3600);

/// Used when the REST API is unreachable.
const FALLBACK: &[(&str, &str)] = &[
    ("12.3", "Long Term Support"),
    ("11.8", "Long Term Support"),
    ("11.4", "Long Term Support"),
    ("10.11", "Long Term Support"),
];

#[derive(Debug, Clone, Serialize)]
pub struct VersionInfo {
    pub id: String,
    /// "Stable", "RC", ...
    pub status: String,
    pub lts: bool,
    pub eol: Option<String>,
    pub latest: Option<String>,
    /// Official repository has packages for this OS release.
    pub available: bool,
    pub recommended: bool,
}

#[derive(Deserialize)]
struct MajorList {
    major_releases: Vec<Major>,
}
#[derive(Deserialize)]
struct Major {
    release_id: String,
    release_status: String,
    release_support_type: String,
    release_eol_date: Option<String>,
}
#[derive(Deserialize)]
struct Latest {
    releases: std::collections::HashMap<String, serde_json::Value>,
}

#[derive(Clone, Default)]
pub struct VersionCache {
    inner: Arc<Mutex<Option<(Instant, Vec<VersionInfo>)>>>,
}

impl VersionCache {
    pub async fn get(&self, os: &OsInfo, refresh: bool) -> Result<Vec<VersionInfo>> {
        let mut guard = self.inner.lock().await;
        if let Some((at, list)) = guard.as_ref() {
            if !refresh && at.elapsed() < CACHE_TTL {
                return Ok(list.clone());
            }
        }
        let list = fetch(os).await?;
        *guard = Some((Instant::now(), list.clone()));
        Ok(list)
    }
}

fn client(follow_redirects: bool) -> Result<reqwest::Client> {
    let policy = if follow_redirects {
        reqwest::redirect::Policy::limited(5)
    } else {
        reqwest::redirect::Policy::none()
    };
    Ok(reqwest::Client::builder()
        .user_agent(concat!("mdbpanel/", env!("CARGO_PKG_VERSION")))
        .timeout(Duration::from_secs(20))
        .redirect(policy)
        .build()?)
}

/// URL whose existence proves the repo serves this OS release.
pub fn probe_url(os: &OsInfo, version: &str) -> Option<String> {
    match os.family {
        OsFamily::Debian if !os.codename.is_empty() => Some(format!(
            "{REPO_BASE}/{version}/repo/{}/dists/{}/Release",
            os.id, os.codename
        )),
        OsFamily::Rhel => Some(format!(
            "{REPO_BASE}/{version}/yum/rhel/{}/{}/repodata/repomd.xml",
            os.major_version(),
            os.arch
        )),
        _ => None,
    }
}

async fn fetch(os: &OsInfo) -> Result<Vec<VersionInfo>> {
    let http = client(true)?;
    let majors: Vec<(String, String, String, Option<String>)> = match http
        .get(RELEASES_API)
        .send()
        .await
        .and_then(|r| r.error_for_status())
    {
        Ok(resp) => resp
            .json::<MajorList>()
            .await
            .context("parsing MariaDB release list")?
            .major_releases
            .into_iter()
            .filter(|m| m.release_status == "Stable" || m.release_status == "RC")
            .map(|m| (m.release_id, m.release_status, m.release_support_type, m.release_eol_date))
            .collect(),
        Err(e) => {
            tracing::warn!("MariaDB release API unreachable ({e}), using built-in list");
            FALLBACK
                .iter()
                .map(|(id, sup)| (id.to_string(), "Stable".to_string(), sup.to_string(), None))
                .collect()
        }
    };

    let probe = client(false)?;
    let tasks = majors.into_iter().map(|(id, status, support, eol)| {
        let http = http.clone();
        let probe = probe.clone();
        let os = os.clone();
        async move {
            let available = match probe_url(&os, &id) {
                Some(url) => probe
                    .head(&url)
                    .send()
                    .await
                    .map(|r| r.status().is_success() || r.status().is_redirection())
                    .unwrap_or(false),
                None => false,
            };
            let latest = latest_patch(&http, &id).await;
            VersionInfo {
                lts: support.contains("Long Term"),
                id,
                status,
                eol,
                latest,
                available,
                recommended: false,
            }
        }
    });
    let mut list: Vec<VersionInfo> = futures::future::join_all(tasks).await;
    list.sort_by(|a, b| version_key(&b.id).cmp(&version_key(&a.id)));
    if let Some(rec) = list.iter_mut().find(|v| v.lts && v.available && v.status == "Stable") {
        rec.recommended = true;
    }
    Ok(list)
}

async fn latest_patch(http: &reqwest::Client, major: &str) -> Option<String> {
    let url = format!("{RELEASES_API}{major}/latest/");
    let resp = http.get(url).send().await.ok()?.error_for_status().ok()?;
    let latest: Latest = resp.json().await.ok()?;
    latest.releases.keys().max_by_key(|k| version_key(k)).cloned()
}

/// "11.8.10" -> [11, 8, 10] for numeric ordering.
pub fn version_key(v: &str) -> Vec<u32> {
    v.split('.').map(|p| p.parse().unwrap_or(0)).collect()
}

pub fn is_valid_major(v: &str) -> bool {
    let parts: Vec<&str> = v.split('.').collect();
    parts.len() == 2 && parts.iter().all(|p| !p.is_empty() && p.len() <= 3 && p.chars().all(|c| c.is_ascii_digit()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_major() {
        assert!(is_valid_major("11.8"));
        assert!(is_valid_major("10.11"));
        assert!(!is_valid_major("11"));
        assert!(!is_valid_major("11.8.1"));
        assert!(!is_valid_major("11.8; rm -rf /"));
    }

    #[test]
    fn orders_versions_numerically() {
        assert!(version_key("10.11") > version_key("10.6"));
        assert!(version_key("11.8.10") > version_key("11.8.9"));
    }

    #[test]
    fn probe_urls() {
        let u = OsInfo::from_os_release("ID=ubuntu\nVERSION_ID=\"26.04\"\nVERSION_CODENAME=resolute\n");
        assert_eq!(
            probe_url(&u, "11.8").unwrap(),
            "https://dlm.mariadb.com/repo/mariadb-server/11.8/repo/ubuntu/dists/resolute/Release"
        );
        let a = OsInfo::from_os_release("ID=\"almalinux\"\nID_LIKE=\"rhel\"\nVERSION_ID=\"9.5\"\n");
        assert!(probe_url(&a, "11.8").unwrap().contains("/yum/rhel/9/"));
    }
}
