//! phpMyAdmin: install/remove, one-click sign-on and the authenticated proxy.

pub mod proxy;
pub mod templates;

use crate::jobs::JobCtx;
use crate::mariadb::sqlutil::{account, literal};
use crate::mariadb::MariaDb;
use crate::osinfo::{OsFamily, OsInfo};
use crate::util::{now, random_token};
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::SqlitePool;
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use templates::*;
use tokio::sync::Mutex;

pub const JOB_KIND: &str = "phpmyadmin";
const VERSION_URL: &str = "https://www.phpmyadmin.net/home_page/version.json";
const TEMP_USER_TTL: i64 = 12 * 3600;
const TOKEN_TTL: i64 = 60;
const K_PORT: &str = "pma.port";
const K_ENABLED: &str = "pma.enabled";
const K_VERSION: &str = "pma.version";
const K_SECRET: &str = "pma.proxy_secret";
const K_TEMP_USERS: &str = "pma.temp_users";

#[derive(Clone)]
pub struct Pma {
    db: SqlitePool,
    os: Arc<OsInfo>,
    mdb: MariaDb,
    /// one-time token -> (user, password, expires)
    tokens: Arc<Mutex<HashMap<String, (String, String, i64)>>>,
}

#[derive(Debug, Serialize)]
pub struct Status {
    pub installed: bool,
    pub enabled: bool,
    pub version: Option<String>,
    pub port: Option<u16>,
    pub nginx_active: bool,
    pub php_fpm_active: bool,
    pub active_sessions: usize,
    pub active_job: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
struct TempUser {
    user: String,
    created: i64,
}

pub struct ProxyTarget {
    pub port: u16,
    pub secret: String,
}

async fn service_active(unit: &str) -> bool {
    crate::mariadb::cmd_output("systemctl", &["is-active", unit]).await.map(|s| s.trim() == "active").unwrap_or(false)
}

/// php-fpm unit name (php8.5-fpm on Debian, php-fpm on RHEL).
async fn fpm_unit(os: &OsInfo) -> Option<String> {
    if os.family == OsFamily::Rhel {
        return Some("php-fpm".into());
    }
    let out = crate::mariadb::cmd_output("systemctl", &["list-unit-files", "--no-legend", "php*-fpm.service"]).await.ok()?;
    out.lines().filter_map(|l| l.split_whitespace().next()).filter(|u| u.ends_with("-fpm.service")).max().map(|u| u.trim_end_matches(".service").to_string())
}

fn fpm_socket(os: &OsInfo) -> Option<String> {
    let candidates: Vec<std::path::PathBuf> = match os.family {
        OsFamily::Rhel => vec!["/run/php-fpm/www.sock".into()],
        _ => std::fs::read_dir("/run/php")
            .map(|rd| rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "sock")).collect())
            .unwrap_or_default(),
    };
    let mut c: Vec<String> = candidates.into_iter().filter(|p| p.exists()).map(|p| p.display().to_string()).collect();
    c.sort();
    c.pop()
}

/// User that php-fpm's default pool runs as (needs read access to our files).
fn fpm_user(os: &OsInfo) -> String {
    let glob_dirs = match os.family {
        OsFamily::Rhel => vec!["/etc/php-fpm.d/www.conf".to_string()],
        _ => std::fs::read_dir("/etc/php")
            .map(|rd| rd.flatten().map(|e| format!("{}/fpm/pool.d/www.conf", e.path().display())).collect())
            .unwrap_or_default(),
    };
    for f in glob_dirs {
        if let Ok(text) = std::fs::read_to_string(&f) {
            if let Some(u) = text.lines().find_map(|l| l.trim().strip_prefix("user").and_then(|r| r.trim().strip_prefix('=')).map(|v| v.trim().to_string())) {
                return u;
            }
        }
    }
    if os.family == OsFamily::Rhel { "apache".into() } else { "www-data".into() }
}

fn free_local_port() -> u16 {
    for _ in 0..50 {
        let p = 20000 + (u16::from_le_bytes(crate::util::random_bytes::<2>()) % 40000);
        if std::net::TcpListener::bind(("127.0.0.1", p)).is_ok() {
            return p;
        }
    }
    28080
}

impl Pma {
    pub fn new(db: SqlitePool, os: Arc<OsInfo>, mdb: MariaDb) -> Self {
        Self { db, os, mdb, tokens: Default::default() }
    }

    async fn get(&self, k: &str) -> Option<String> {
        crate::db::get_setting(&self.db, k).await.ok().flatten()
    }

    pub fn installed(&self) -> bool {
        Path::new(PMA_DIR).join("index.php").exists() && Path::new(NGINX_CONF).exists()
    }

    pub async fn status(&self, active_job: Option<String>) -> Status {
        let fpm = fpm_unit(&self.os).await;
        Status {
            installed: self.installed(),
            enabled: self.get(K_ENABLED).await.as_deref() == Some("1"),
            version: self.get(K_VERSION).await,
            port: self.get(K_PORT).await.and_then(|p| p.parse().ok()),
            nginx_active: service_active("nginx").await,
            php_fpm_active: match fpm {
                Some(u) => service_active(&u).await,
                None => false,
            },
            active_sessions: self.temp_users().await.len(),
            active_job,
        }
    }

    /// Where the proxy should forward, if phpMyAdmin is installed and enabled.
    pub async fn target(&self) -> Option<ProxyTarget> {
        if self.get(K_ENABLED).await.as_deref() != Some("1") || !self.installed() {
            return None;
        }
        Some(ProxyTarget { port: self.get(K_PORT).await?.parse().ok()?, secret: self.get(K_SECRET).await? })
    }

    pub async fn set_enabled(&self, on: bool) -> Result<()> {
        if on && !self.installed() {
            bail!("phpMyAdmin is not installed");
        }
        crate::db::set_setting(&self.db, K_ENABLED, if on { "1" } else { "0" }).await?;
        if !on {
            self.drop_all_temp_users().await?;
        }
        Ok(())
    }

    // ------------------------------------------------------------ sign-on

    async fn temp_users(&self) -> Vec<TempUser> {
        self.get(K_TEMP_USERS).await.and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
    }

    async fn save_temp_users(&self, v: &[TempUser]) -> Result<()> {
        crate::db::set_setting(&self.db, K_TEMP_USERS, &serde_json::to_string(v)?).await
    }

    /// Create a short-lived MariaDB admin account and a one-time token for it.
    pub async fn create_sso(&self) -> Result<String> {
        if self.target().await.is_none() {
            bail!("phpMyAdmin is not enabled");
        }
        let user = format!("mdbpanel_pma_{}", random_token::<5>());
        let password = random_token::<24>();
        let pool = self.mdb.pool().await?;
        // "localhost" = Unix socket; "127.0.0.1" = TCP (used on SELinux systems).
        for host in ["localhost", "127.0.0.1"] {
            let acct = account(&user, host);
            for sql in [
                format!("CREATE USER {acct} IDENTIFIED BY {}", literal(&password)),
                format!("GRANT ALL PRIVILEGES ON *.* TO {acct} WITH GRANT OPTION"),
            ] {
                sqlx::raw_sql(sqlx::AssertSqlSafe(sql)).execute(&pool).await.context("creating sign-on account")?;
            }
        }
        let mut users = self.temp_users().await;
        users.push(TempUser { user: user.clone(), created: now() });
        self.save_temp_users(&users).await?;

        let token = random_token::<24>();
        let mut tokens = self.tokens.lock().await;
        tokens.retain(|_, (_, _, exp)| *exp > now());
        tokens.insert(token.clone(), (user, password, now() + TOKEN_TTL));
        Ok(token)
    }

    /// Consume a one-time token (called by the proxy).
    pub async fn take_token(&self, token: &str) -> Option<(String, String)> {
        let (u, p, exp) = self.tokens.lock().await.remove(token)?;
        (exp > now()).then_some((u, p))
    }

    async fn drop_users(&self, users: &[TempUser]) {
        let Ok(pool) = self.mdb.pool().await else { return };
        for u in users {
            for host in ["localhost", "127.0.0.1"] {
                let _ = sqlx::raw_sql(sqlx::AssertSqlSafe(format!("DROP USER IF EXISTS {}", account(&u.user, host)))).execute(&pool).await;
            }
        }
    }

    pub async fn drop_all_temp_users(&self) -> Result<usize> {
        let users = self.temp_users().await;
        self.drop_users(&users).await;
        self.save_temp_users(&[]).await?;
        Ok(users.len())
    }

    /// Remove sign-on accounts older than the TTL; runs periodically.
    pub fn spawn_cleanup(&self) {
        let me = self.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(900)).await;
                let users = me.temp_users().await;
                let (old, keep): (Vec<_>, Vec<_>) = users.into_iter().partition(|u| now() - u.created > TEMP_USER_TTL);
                if !old.is_empty() {
                    me.drop_users(&old).await;
                    let _ = me.save_temp_users(&keep).await;
                    tracing::info!("removed {} expired phpMyAdmin sign-on account(s)", old.len());
                }
            }
        });
    }

    // ------------------------------------------------------------ install

    pub async fn install(self, ctx: JobCtx) -> Result<()> {
        let os = self.os.clone();
        if self.mdb.server_binary().is_none() {
            bail!("Install MariaDB first");
        }
        let socket = self.mdb.socket_path().unwrap_or("/run/mysqld/mysqld.sock").to_string();

        ctx.step(5, "Installing nginx and PHP").await;
        match os.family {
            OsFamily::Debian => {
                let env = [("DEBIAN_FRONTEND", "noninteractive"), ("NEEDRESTART_MODE", "l")];
                ctx.run_env("apt-get", &["-oDPkg::Lock::Timeout=300", "update"], &env).await?;
                ctx.run_env(
                    "apt-get",
                    &["-oDPkg::Lock::Timeout=300", "install", "-y", "--no-install-recommends", "nginx", "php-fpm", "php-mysql", "php-mbstring",
                      "php-xml", "php-zip", "php-gd", "php-curl", "php-intl", "php-bcmath"],
                    &env,
                )
                .await?;
                // The stock site listens publicly on :80 — we only want our loopback vhost.
                for f in ["/etc/nginx/sites-enabled/default"] {
                    if Path::new(f).exists() {
                        std::fs::remove_file(f)?;
                        ctx.log(&format!("Removed {f}")).await;
                    }
                }
            }
            OsFamily::Rhel => {
                ctx.run("dnf", &["-y", "install", "--setopt=strict=0", "nginx", "php-fpm", "php-mysqlnd", "php-mbstring", "php-xml", "php-gd",
                                 "php-intl", "php-bcmath", "php-json", "php-sodium", "tar"]).await?;
            }
            OsFamily::Unknown => bail!("unsupported OS"),
        }
        let fpm = fpm_unit(&os).await.context("php-fpm service not found after install")?;
        ctx.run("systemctl", &["enable", "--now", &fpm]).await?;
        let mut fpm_sock = None;
        for _ in 0..20 {
            fpm_sock = fpm_socket(&os);
            if fpm_sock.is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        let fpm_sock = fpm_sock.context("php-fpm socket not found")?;
        let php_user = fpm_user(&os);
        ctx.log(&format!("php-fpm: {fpm} ({fpm_sock}, user {php_user})")).await;

        ctx.step(35, "Downloading phpMyAdmin").await;
        let http = reqwest::Client::builder().timeout(Duration::from_secs(300)).user_agent("mdbpanel").build()?;
        let meta: serde_json::Value = http.get(VERSION_URL).send().await?.error_for_status()?.json().await?;
        let version = meta["version"].as_str().context("phpMyAdmin version feed changed")?.to_string();
        if !version.chars().all(|c| c.is_ascii_digit() || c == '.') {
            bail!("unexpected phpMyAdmin version '{version}'");
        }
        let base = format!("https://files.phpmyadmin.net/phpMyAdmin/{version}/phpMyAdmin-{version}-all-languages.tar.gz");
        ctx.log(&format!("phpMyAdmin {version}: {base}")).await;
        let tarball = http.get(&base).send().await?.error_for_status()?.bytes().await?;
        let expected = http.get(format!("{base}.sha256")).send().await?.error_for_status()?.text().await?;
        let expected = expected.split_whitespace().next().unwrap_or_default().to_ascii_lowercase();
        let actual = hex::encode(Sha256::digest(&tarball));
        if expected != actual {
            bail!("checksum mismatch for phpMyAdmin download (expected {expected}, got {actual})");
        }
        ctx.log(&format!("Downloaded {} KB, SHA-256 verified", tarball.len() / 1024)).await;

        ctx.step(55, "Unpacking").await;
        let staging = format!("{WEB_ROOT}.staging");
        let _ = std::fs::remove_dir_all(&staging);
        std::fs::create_dir_all(&staging)?;
        let tar_path = format!("{staging}/pma.tar.gz");
        std::fs::write(&tar_path, &tarball)?;
        ctx.run("tar", &["-xzf", &tar_path, "-C", &staging, "--strip-components=1", "--no-same-owner"]).await?;
        std::fs::remove_file(&tar_path)?;
        let _ = std::fs::remove_dir_all(format!("{staging}/setup"));

        ctx.step(65, "Writing configuration").await;
        let blowfish = random_token::<32>();
        std::fs::write(format!("{staging}/config.inc.php"), config_inc(&blowfish, &socket, os.family == OsFamily::Rhel))?;
        std::fs::write(format!("{staging}/{SIGNON_SCRIPT}"), signon_php(os.family == OsFamily::Rhel))?;
        std::fs::create_dir_all(WEB_ROOT)?;
        let _ = std::fs::remove_dir_all(PMA_DIR);
        std::fs::rename(&staging, PMA_DIR)?;

        let secret = random_token::<32>();
        std::fs::write(SECRET_FILE, secret_php(&secret))?;
        std::fs::create_dir_all(TMP_DIR)?;
        ctx.run("chown", &[&format!("root:{php_user}"), SECRET_FILE]).await?;
        crate::config::set_mode(Path::new(SECRET_FILE), 0o640);
        ctx.run("chown", &["-R", &format!("{php_user}:{php_user}"), TMP_DIR]).await?;
        crate::config::set_mode(Path::new(TMP_DIR), 0o700);
        // /var/lib/mdbpanel is 0700; php needs to traverse into the tmp dir.
        crate::config::set_mode(Path::new("/var/lib/mdbpanel"), 0o711);

        let port = match self.get(K_PORT).await.and_then(|p| p.parse::<u16>().ok()) {
            Some(p) => p,
            None => free_local_port(),
        };
        std::fs::write(NGINX_CONF, nginx_conf(port, &fpm_sock))?;
        ctx.log(&format!("nginx vhost on 127.0.0.1:{port}")).await;

        if os.family == OsFamily::Rhel {
            ctx.step(72, "Configuring SELinux").await;
            let p = port.to_string();
            if ctx.run("semanage", &["port", "-a", "-t", "http_port_t", "-p", "tcp", &p]).await.is_err() {
                let _ = ctx.run("semanage", &["port", "-m", "-t", "http_port_t", "-p", "tcp", &p]).await;
            }
            let _ = ctx.run("setsebool", &["-P", "httpd_can_network_connect_db", "1"]).await;
            let _ = ctx.run("restorecon", &["-R", WEB_ROOT]).await;
        }

        ctx.step(80, "Starting nginx").await;
        ctx.run("nginx", &["-t"]).await?;
        ctx.run("systemctl", &["enable", "nginx"]).await?;
        if service_active("nginx").await {
            ctx.run("systemctl", &["reload", "nginx"]).await?;
        } else {
            ctx.run("systemctl", &["start", "nginx"]).await?;
        }

        ctx.step(90, "Verifying").await;
        let local = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).build()?;
        let r = local.get(format!("http://127.0.0.1:{port}/pma/index.php")).send().await?;
        ctx.log(&format!("GET /pma/index.php -> HTTP {}", r.status())).await;
        if r.status().is_server_error() || r.status() == reqwest::StatusCode::NOT_FOUND {
            let body = r.text().await.unwrap_or_default();
            bail!("phpMyAdmin did not respond correctly: {}", body.chars().take(300).collect::<String>());
        }
        for (k, v) in [(K_PORT, port.to_string()), (K_SECRET, secret), (K_VERSION, version.clone()), (K_ENABLED, "1".into())] {
            crate::db::set_setting(&self.db, k, &v).await?;
        }
        ctx.log(&format!("phpMyAdmin {version} is ready at /pma/ (behind the panel login)")).await;
        Ok(())
    }

    pub async fn remove(self, ctx: JobCtx) -> Result<()> {
        ctx.step(10, "Signing out all phpMyAdmin sessions").await;
        let n = self.drop_all_temp_users().await?;
        ctx.log(&format!("Removed {n} sign-on account(s)")).await;
        crate::db::set_setting(&self.db, K_ENABLED, "0").await?;

        ctx.step(40, "Removing phpMyAdmin files and nginx vhost").await;
        for f in [NGINX_CONF, SECRET_FILE] {
            if Path::new(f).exists() {
                std::fs::remove_file(f)?;
                ctx.log(&format!("Removed {f}")).await;
            }
        }
        for d in [PMA_DIR, TMP_DIR] {
            if Path::new(d).exists() {
                std::fs::remove_dir_all(d)?;
                ctx.log(&format!("Removed {d}")).await;
            }
        }
        ctx.step(80, "Reloading nginx").await;
        if service_active("nginx").await {
            ctx.run("systemctl", &["reload", "nginx"]).await?;
        }
        ctx.log("nginx and PHP packages were left installed").await;
        Ok(())
    }
}
