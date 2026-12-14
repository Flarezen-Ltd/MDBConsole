use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const DEFAULT_CONFIG_PATH: &str = "/etc/mdbpanel/config.toml";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    /// Address to bind, e.g. "0.0.0.0"
    #[serde(default = "default_bind")]
    pub bind: String,
    /// Panel port (chosen randomly at install time).
    pub port: u16,
    /// Directory for SQLite DB, TLS material and job data.
    #[serde(default = "default_data_dir")]
    pub data_dir: PathBuf,
    /// Serve HTTPS (self-signed cert is generated when missing).
    #[serde(default = "default_true")]
    pub tls: bool,
    /// Development mode: relaxes cookie `Secure` flag, enables mock system actions.
    #[serde(default)]
    pub dev: bool,
    /// Session lifetime in hours.
    #[serde(default = "default_session_hours")]
    pub session_hours: i64,
}

fn default_bind() -> String {
    "0.0.0.0".into()
}
fn default_data_dir() -> PathBuf {
    "/var/lib/mdbpanel".into()
}
fn default_true() -> bool {
    true
}
fn default_session_hours() -> i64 {
    12
}

impl Config {
    pub fn load(path: &Path) -> Result<Self> {
        let raw = std::fs::read_to_string(path)
            .with_context(|| format!("reading config {}", path.display()))?;
        toml::from_str(&raw).with_context(|| format!("parsing config {}", path.display()))
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let body = format!(
            "# mdbpanel configuration\n{}",
            toml::to_string_pretty(self)?
        );
        std::fs::write(path, body)?;
        set_mode(path, 0o600);
        Ok(())
    }

    pub fn db_path(&self) -> PathBuf {
        self.data_dir.join("panel.db")
    }
    pub fn tls_dir(&self) -> PathBuf {
        self.data_dir.join("tls")
    }
    pub fn master_key_path(&self) -> PathBuf {
        self.data_dir.join("master.key")
    }
}

pub fn config_path() -> PathBuf {
    std::env::var_os("MDBPANEL_CONFIG")
        .map(PathBuf::from)
        .unwrap_or_else(|| DEFAULT_CONFIG_PATH.into())
}

#[cfg(unix)]
pub fn set_mode(path: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode));
}
#[cfg(not(unix))]
pub fn set_mode(_path: &Path, _mode: u32) {}
