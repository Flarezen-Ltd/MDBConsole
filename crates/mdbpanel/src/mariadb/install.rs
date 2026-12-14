//! Install / uninstall jobs.

use super::baseconfig::{self, BaseConfigInput};
use super::versions::{probe_url, REPO_BASE};
use super::{MariaDb, ADMIN_USER, SERVICE};
use crate::jobs::JobCtx;
use crate::osinfo::OsFamily;
use anyhow::{bail, Context, Result};
use sqlx::SqlitePool;
use std::path::Path;
use std::time::Duration;

const APT_KEY_URL: &str = "https://supplychain.mariadb.com/mariadb-keyring-2019.gpg";
const RPM_KEY_URL: &str = "https://supplychain.mariadb.com/MariaDB-Server-GPG-KEY";
const APT_KEYRING: &str = "/etc/apt/keyrings/mariadb-keyring.pgp";
const APT_SOURCES: &str = "/etc/apt/sources.list.d/mariadb.sources";
const APT_PIN: &str = "/etc/apt/preferences.d/mariadb-pin";
const RPM_REPO: &str = "/etc/yum.repos.d/mariadb.repo";

const APT_ENV: &[(&str, &str)] = &[("DEBIAN_FRONTEND", "noninteractive"), ("NEEDRESTART_MODE", "l")];
const APT_LOCK: &str = "-oDPkg::Lock::Timeout=300";

pub async fn install(ctx: JobCtx, mdb: MariaDb, db: SqlitePool, version: String) -> Result<()> {
    let os = mdb.os.clone();
    if mdb.server_binary().is_some() {
        bail!("MariaDB is already installed on this server");
    }
    ctx.log(&format!("Installing MariaDB {version} on {} ({})", os.pretty_name, os.arch)).await;

    ctx.step(5, "Checking repository availability").await;
    let probe = probe_url(&os, &version).context("unsupported OS family")?;
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(60))
        .redirect(reqwest::redirect::Policy::none())
        .build()?;
    let st = http.head(&probe).send().await?.status();
    if !(st.is_success() || st.is_redirection()) {
        bail!("MariaDB {version} has no official packages for {} (HTTP {st})", os.pretty_name);
    }
    ctx.log("Repository is available for this OS").await;

    ctx.step(10, "Adding the official MariaDB repository").await;
    let http = reqwest::Client::builder().timeout(Duration::from_secs(60)).build()?;
    match os.family {
        OsFamily::Debian => {
            let key = http.get(APT_KEY_URL).send().await?.error_for_status()?.bytes().await?;
            std::fs::create_dir_all("/etc/apt/keyrings")?;
            std::fs::write(APT_KEYRING, &key)?;
            ctx.log(&format!("Wrote signing key {APT_KEYRING}")).await;
            std::fs::write(
                APT_SOURCES,
                format!(
                    "X-Repolib-Name: MariaDB {version}\nTypes: deb\nURIs: {REPO_BASE}/{version}/repo/{}\nSuites: {}\nComponents: main\nSigned-By: {APT_KEYRING}\n",
                    os.id, os.codename
                ),
            )?;
            // Prefer MariaDB's repo over the distro's own mariadb packages.
            std::fs::write(APT_PIN, "Package: *\nPin: origin dlm.mariadb.com\nPin-Priority: 1000\n")?;
            ctx.log(&format!("Wrote {APT_SOURCES} and {APT_PIN}")).await;
        }
        OsFamily::Rhel => {
            std::fs::write(
                RPM_REPO,
                format!(
                    "[mariadb-main]\nname = MariaDB Server {version}\nbaseurl = {REPO_BASE}/{version}/yum/rhel/{}/{}\ngpgkey = {RPM_KEY_URL}\ngpgcheck = 1\nenabled = 1\nmodule_hotfixes = 1\n",
                    os.major_version(),
                    os.arch
                ),
            )?;
            ctx.log(&format!("Wrote {RPM_REPO}")).await;
            if os.major_version() == "8" {
                let _ = ctx.run("dnf", &["-y", "-q", "module", "disable", "mariadb", "mysql"]).await;
            }
        }
        OsFamily::Unknown => bail!("unsupported OS"),
    }

    ctx.step(20, "Refreshing package index").await;
    match os.family {
        OsFamily::Debian => ctx.run_env("apt-get", &[APT_LOCK, "update"], APT_ENV).await?,
        _ => ctx.run("dnf", &["-y", "makecache", "--repo", "mariadb-main"]).await?,
    }

    ctx.step(35, "Installing MariaDB packages (this can take a few minutes)").await;
    match os.family {
        OsFamily::Debian => {
            ctx.run_env(
                "apt-get",
                &[APT_LOCK, "install", "-y", "--no-install-recommends", "-oDpkg::Options::=--force-confdef",
                  "-oDpkg::Options::=--force-confold", "mariadb-server", "mariadb-client", "mariadb-backup", "galera-4"],
                APT_ENV,
            )
            .await?
        }
        _ => ctx.run("dnf", &["-y", "install", "MariaDB-server", "MariaDB-client", "MariaDB-backup", "galera-4"]).await?,
    }
    if mdb.server_binary().is_none() {
        bail!("packages installed but the MariaDB server binary was not found");
    }

    ctx.step(70, "Writing Galera-ready base configuration").await;
    let server_id = match crate::db::get_setting(&db, "mariadb.server_id").await? {
        Some(v) => v.parse().unwrap_or(1),
        None => {
            let b = crate::util::random_bytes::<4>();
            let id = (u32::from_le_bytes(b) % 4_000_000_000).max(1);
            crate::db::set_setting(&db, "mariadb.server_id", &id.to_string()).await?;
            id
        }
    };
    let hostname = sysinfo::System::host_name().unwrap_or_else(|_| "node1".into());
    let total_mem = sysinfo::System::new()
        .map(|mut s| {
            s.refresh_memory();
            s.total_memory()
        })
        .unwrap_or(2 << 30);
    let cnf = baseconfig::render(&BaseConfigInput { server_id, hostname: &hostname, total_mem_bytes: total_mem });
    let cnf_path = mdb.panel_cnf_path();
    std::fs::create_dir_all(cnf_path.parent().unwrap())?;
    std::fs::write(&cnf_path, &cnf)?;
    ctx.log(&format!("Wrote {} (server_id={server_id}, node={hostname})", cnf_path.display())).await;

    ctx.step(78, "Starting MariaDB with the new configuration").await;
    let _ = ctx.run("systemctl", &["enable", SERVICE]).await;
    if let Err(e) = ctx.run("systemctl", &["restart", SERVICE]).await {
        ctx.log_stream("err", "MariaDB failed to start with the panel config — rolling it back").await;
        let _ = ctx.run("journalctl", &["-u", SERVICE, "-n", "30", "--no-pager", "-o", "cat"]).await;
        let backup = cnf_path.with_extension("cnf.failed");
        let _ = std::fs::rename(&cnf_path, &backup);
        ctx.run("systemctl", &["restart", SERVICE]).await.context("MariaDB also fails without the panel config")?;
        bail!("panel base config was rejected ({e}); saved as {}", backup.display());
    }
    wait_for_socket(&mdb).await?;

    ctx.step(88, "Securing the installation & creating the panel admin user").await;
    let password = crate::util::random_token::<24>();
    let host = sql_escape(&hostname);
    let sql = format!(
        "DROP USER IF EXISTS ''@'localhost';\n\
         DROP USER IF EXISTS ''@'{host}';\n\
         DELETE FROM mysql.global_priv WHERE User='root' AND Host NOT IN ('localhost','127.0.0.1','::1');\n\
         DROP DATABASE IF EXISTS test;\n\
         DELETE FROM mysql.db WHERE Db='test' OR Db='test\\\\_%';\n\
         DROP USER IF EXISTS '{ADMIN_USER}'@'localhost';\n\
         CREATE USER '{ADMIN_USER}'@'localhost' IDENTIFIED VIA mysql_native_password USING PASSWORD('{password}');\n\
         GRANT ALL PRIVILEGES ON *.* TO '{ADMIN_USER}'@'localhost' WITH GRANT OPTION;\n\
         FLUSH PRIVILEGES;\n"
    );
    ctx.run_stdin("mariadb", &["--protocol=socket", "-uroot"], &sql).await?;
    mdb.save_admin_secret(&password)?;
    mdb.reset_pool().await;
    ctx.log("Removed anonymous users, remote root and the test database").await;

    ctx.step(95, "Verifying").await;
    let pool = mdb.pool().await?;
    let v: String = sqlx::query_scalar("SELECT VERSION()").fetch_one(&pool).await?;
    let binlog: i64 = sqlx::query_scalar("SELECT @@log_bin").fetch_one(&pool).await.unwrap_or(0);
    ctx.log(&format!("Connected: MariaDB {v}, binary log {}", if binlog == 1 { "ON" } else { "OFF" })).await;
    crate::db::set_setting(&db, "mariadb.installed_major", &version).await?;
    ctx.log("MariaDB is installed and running. Port 3306 stays closed in the firewall until you allow specific IPs.").await;
    Ok(())
}

pub async fn uninstall(ctx: JobCtx, mdb: MariaDb, db: SqlitePool, purge_data: bool) -> Result<()> {
    let os = mdb.os.clone();
    ctx.step(5, "Stopping MariaDB").await;
    mdb.reset_pool().await;
    let _ = ctx.run("systemctl", &["stop", SERVICE]).await;
    let _ = ctx.run("systemctl", &["disable", SERVICE]).await;

    ctx.step(20, "Removing packages").await;
    match os.family {
        OsFamily::Debian => {
            let listed = super::cmd_output("dpkg-query", &["-W", "-f=${db:Status-Abbrev} ${Package}\n"]).await?;
            let pkgs: Vec<&str> = listed
                .lines()
                .filter(|l| l.starts_with("ii") || l.starts_with("rc"))
                .filter_map(|l| l.split_whitespace().nth(1))
                .filter(|p| p.starts_with("mariadb-") || p.starts_with("galera-") || *p == "mysql-common" || p.starts_with("libmariadb"))
                .collect();
            if pkgs.is_empty() {
                ctx.log("No MariaDB packages installed").await;
            } else {
                let mut args = vec![APT_LOCK, "purge", "-y"];
                args.extend(pkgs);
                ctx.run_env("apt-get", &args, APT_ENV).await?;
            }
            ctx.run_env("apt-get", &[APT_LOCK, "autoremove", "-y", "--purge"], APT_ENV).await?;
        }
        _ => ctx.run("dnf", &["-y", "remove", "MariaDB-server", "MariaDB-client", "MariaDB-backup", "MariaDB-common", "MariaDB-shared", "galera-4"]).await?,
    }

    ctx.step(70, "Removing repository configuration").await;
    for f in [APT_SOURCES, APT_PIN, APT_KEYRING, RPM_REPO] {
        if Path::new(f).exists() {
            std::fs::remove_file(f)?;
            ctx.log(&format!("Removed {f}")).await;
        }
    }
    let cnf = mdb.panel_cnf_path();
    if cnf.exists() {
        std::fs::remove_file(&cnf)?;
    }
    mdb.remove_admin_secret();

    if purge_data {
        ctx.step(85, "Deleting data directory").await;
        for dir in ["/var/lib/mysql", "/etc/mysql", "/var/log/mysql"] {
            if Path::new(dir).exists() {
                std::fs::remove_dir_all(dir).with_context(|| format!("removing {dir}"))?;
                ctx.log(&format!("Deleted {dir}")).await;
            }
        }
    } else {
        ctx.log("Data directory /var/lib/mysql was kept").await;
    }
    sqlx::query("DELETE FROM settings WHERE key = 'mariadb.installed_major'").execute(&db).await?;
    ctx.log("MariaDB has been removed").await;
    Ok(())
}

async fn wait_for_socket(mdb: &MariaDb) -> Result<()> {
    for _ in 0..30 {
        if mdb.socket_path().is_some() {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    bail!("MariaDB socket did not appear within 30s")
}

fn sql_escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('\'', "\\'")
}
