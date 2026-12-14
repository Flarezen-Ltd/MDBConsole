//! Host OS detection. We support two families: Debian-like (Ubuntu) and RHEL-like (AlmaLinux).

use serde::Serialize;
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum OsFamily {
    Debian,
    Rhel,
    Unknown,
}

#[derive(Debug, Clone, Serialize)]
pub struct OsInfo {
    pub id: String,
    pub version_id: String,
    /// Debian/Ubuntu codename, e.g. "noble"
    pub codename: String,
    pub pretty_name: String,
    pub family: OsFamily,
    pub supported: bool,
    pub arch: String,
}

impl OsInfo {
    pub fn detect() -> Self {
        let raw = std::fs::read_to_string("/etc/os-release").unwrap_or_default();
        Self::from_os_release(&raw)
    }

    pub fn from_os_release(raw: &str) -> Self {
        let kv: HashMap<String, String> = raw
            .lines()
            .filter_map(|l| l.split_once('='))
            .map(|(k, v)| (k.trim().to_string(), v.trim().trim_matches('"').to_string()))
            .collect();
        let id = kv.get("ID").cloned().unwrap_or_default();
        let like = kv.get("ID_LIKE").cloned().unwrap_or_default();
        let version_id = kv.get("VERSION_ID").cloned().unwrap_or_default();
        let family = if id == "ubuntu" || id == "debian" || like.contains("debian") {
            OsFamily::Debian
        } else if ["almalinux", "rocky", "rhel", "centos"].contains(&id.as_str())
            || like.contains("rhel")
        {
            OsFamily::Rhel
        } else {
            OsFamily::Unknown
        };
        let major: u32 = version_id
            .split('.')
            .next()
            .and_then(|v| v.parse().ok())
            .unwrap_or(0);
        let supported = match id.as_str() {
            "ubuntu" => matches!(version_id.as_str(), "22.04" | "24.04" | "26.04"),
            "almalinux" | "rocky" | "rhel" => (8..=10).contains(&major),
            _ => false,
        };
        Self {
            codename: kv.get("VERSION_CODENAME").cloned().unwrap_or_default(),
            pretty_name: kv.get("PRETTY_NAME").cloned().unwrap_or_else(|| id.clone()),
            id,
            version_id,
            family,
            supported,
            arch: std::env::consts::ARCH.to_string(),
        }
    }

    /// Directory where the panel drops its managed MariaDB config.
    pub fn mariadb_conf_dir(&self) -> &'static str {
        match self.family {
            OsFamily::Rhel => "/etc/my.cnf.d",
            _ => "/etc/mysql/mariadb.conf.d",
        }
    }

    pub fn major_version(&self) -> String {
        self.version_id.split('.').next().unwrap_or("").to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_ubuntu() {
        let o = OsInfo::from_os_release(
            "PRETTY_NAME=\"Ubuntu 24.04.4 LTS\"\nID=ubuntu\nID_LIKE=debian\nVERSION_ID=\"24.04\"\n",
        );
        assert_eq!(o.family, OsFamily::Debian);
        assert!(o.supported);
    }

    #[test]
    fn detects_alma() {
        let o = OsInfo::from_os_release(
            "NAME=\"AlmaLinux\"\nID=\"almalinux\"\nID_LIKE=\"rhel centos fedora\"\nVERSION_ID=\"9.5\"\n",
        );
        assert_eq!(o.family, OsFamily::Rhel);
        assert!(o.supported);
        assert_eq!(o.mariadb_conf_dir(), "/etc/my.cnf.d");
    }
}
