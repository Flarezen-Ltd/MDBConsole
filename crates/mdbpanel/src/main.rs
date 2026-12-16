mod alerts;
mod api;
mod auth;
mod backup;
mod cluster;
mod config;
mod db;
mod error;
mod firewall;
mod import;
mod jobs;
mod mariadb;
mod metrics;
mod osinfo;
mod perms;
mod pma;
mod secrets;
mod state;
mod static_files;
mod tls;
mod totp;
mod update;
mod util;

use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand};
use config::Config;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

#[derive(Parser)]
#[command(name = "mdbpanel", version, about = "MDBConsole — MariaDB Management Console")]
struct Cli {
    /// Path to config file (default: /etc/mdbpanel/config.toml or $MDBPANEL_CONFIG)
    #[arg(long, global = true)]
    config: Option<PathBuf>,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Run the panel web server
    Serve,
    /// First-time setup: write config, create database and the admin user
    Init {
        /// Panel port
        #[arg(long)]
        port: u16,
        /// Data directory
        #[arg(long, default_value = "/var/lib/mdbpanel")]
        data_dir: PathBuf,
        /// Email address the first administrator signs in with
        #[arg(long)]
        email: Option<String>,
        /// Administrator login to use when no email is given (signs in with this once, then adds an email)
        #[arg(long, default_value = "admin")]
        username: String,
        /// Disable TLS (development only)
        #[arg(long)]
        no_tls: bool,
        /// Development mode
        #[arg(long)]
        dev: bool,
        /// Print the result as JSON (used by the installer)
        #[arg(long)]
        json: bool,
    },
    /// Reset (or create) a user's password and print the new one. Also re-enables the account.
    ResetPassword {
        /// The user's email address (or legacy username)
        #[arg(long, alias = "email", default_value = "admin")]
        username: String,
        /// Use this password instead of a random one
        #[arg(long)]
        password: Option<String>,
    },
    /// Turn off two-factor authentication for a user (lost phone and recovery codes)
    #[command(name = "disable-2fa")]
    Disable2fa {
        /// The user's email address (or legacy username)
        #[arg(long, alias = "email", default_value = "admin")]
        username: String,
    },
    /// Switch back to the binary kept before the last self-update
    Rollback,
    /// Print panel configuration summary
    Info,
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "mdbpanel=info,tower_http=warn".into()),
        )
        .init();

    let cli = Cli::parse();
    let cfg_path = cli.config.unwrap_or_else(config::config_path);

    match cli.cmd {
        Cmd::Serve => serve(Config::load(&cfg_path)?).await,
        Cmd::Init { port, data_dir, email, username, no_tls, dev, json } => {
            let login = match &email {
                Some(e) if auth::valid_email(e) => e.trim().to_lowercase(),
                Some(e) => bail!("'{e}' is not a valid email address"),
                None => username,
            };
            let cfg = if cfg_path.exists() {
                Config::load(&cfg_path)?
            } else {
                let cfg = Config { bind: "0.0.0.0".into(), port, data_dir, tls: !no_tls, dev, session_hours: 12 };
                cfg.save(&cfg_path)?;
                cfg
            };
            std::fs::create_dir_all(&cfg.data_dir)?;
            config::set_mode(&cfg.data_dir, 0o700);
            let pool = db::open(&cfg.db_path()).await?;
            let password = if auth::user_count(&pool).await? == 0 {
                let p = util::random_password(16);
                auth::upsert_user(&pool, &login, &p).await?;
                Some(p)
            } else {
                None
            };
            if cfg.tls {
                tls::ensure_self_signed(&cfg)?;
            }
            if json {
                println!(
                    "{}",
                    serde_json::json!({ "port": cfg.port, "username": login, "email": login.contains('@').then_some(&login), "password": password, "tls": cfg.tls })
                );
            } else {
                println!("Config   : {}", cfg_path.display());
                println!("Port     : {}", cfg.port);
                match password {
                    Some(p) => println!("Login    : {login}\nPassword : {p}"),
                    None => println!("Admin user already exists (use `mdbpanel reset-password`)"),
                }
            }
            Ok(())
        }
        Cmd::ResetPassword { username, password } => {
            let cfg = Config::load(&cfg_path)?;
            let pool = db::open(&cfg.db_path()).await?;
            let p = password.unwrap_or_else(|| util::random_password(16));
            if p.len() < 10 {
                bail!("password must be at least 10 characters");
            }
            auth::upsert_user(&pool, &username, &p).await?;
            db::audit(&pool, None, None, "auth.password_reset_cli", Some(&username)).await;
            println!("Login    : {username}\nPassword : {p}");
            Ok(())
        }
        Cmd::Disable2fa { username } => {
            let cfg = Config::load(&cfg_path)?;
            let pool = db::open(&cfg.db_path()).await?;
            let done = sqlx::query("UPDATE users SET totp_enabled = 0, totp_secret = NULL, totp_last_step = 0 WHERE lower(username) = lower(?1) OR lower(email) = lower(?1)")
                .bind(&username)
                .execute(&pool)
                .await?;
            if done.rows_affected() == 0 {
                bail!("no such user: {username}");
            }
            sqlx::query("DELETE FROM recovery_codes WHERE user_id IN (SELECT id FROM users WHERE lower(username) = lower(?1) OR lower(email) = lower(?1))").bind(&username).execute(&pool).await?;
            db::audit(&pool, None, None, "auth.2fa_disabled_cli", Some(&username)).await;
            println!("Two-factor authentication disabled for {username}");
            Ok(())
        }
        Cmd::Rollback => {
            update::rollback()?;
            println!("Previous binary restored. Restart with: systemctl restart mdbpanel");
            Ok(())
        }
        Cmd::Info => {
            let cfg = Config::load(&cfg_path)?;
            println!("{}", toml::to_string_pretty(&cfg)?);
            Ok(())
        }
    }
}

async fn serve(cfg: Config) -> Result<()> {
    util::install_crypto_provider();

    let db = db::open(&cfg.db_path()).await?;
    let jobs = jobs::JobManager::new(db.clone()).await?;
    let os = osinfo::OsInfo::detect();
    if !os.supported {
        tracing::warn!("Unsupported OS '{}' — some features may not work", os.pretty_name);
    }
    let os = Arc::new(os);
    let fw = firewall::Firewall::new(firewall::drivers::Backend::for_os(os.family), db.clone(), cfg.port);
    fw.recover().await;
    let mdb = mariadb::MariaDb::new(&cfg, os.clone());
    let pma = pma::Pma::new(db.clone(), os.clone(), mdb.clone());
    pma.spawn_cleanup();
    let secrets = secrets::Secrets::open(&secrets::Secrets::default_path(&cfg.data_dir))?;
    let backups = backup::Backups::new(db.clone(), mdb.clone(), secrets.clone(), jobs.clone(), &cfg.data_dir);
    backup::schedules::spawn_scheduler(backups.clone());
    let live_tls = if cfg.tls {
        let (cert, key) = tls::ensure_self_signed(&cfg)?;
        Some(axum_server::tls_rustls::RustlsConfig::from_pem_file(cert, key).await?)
    } else {
        None
    };
    let state = state::AppState {
        secrets,
        tickets: Arc::new(auth::Tickets::default()),
        tls: tls::TlsState { live: live_tls.clone(), challenges: Default::default() },
        backups,
        firewall: fw,
        pma,
        mariadb: mdb,
        cfg: Arc::new(cfg.clone()),
        db,
        jobs,
        os,
        limiter: Arc::new(auth::LoginLimiter::new(10, Duration::from_secs(15 * 60))),
    };

    metrics::spawn_collector(state.db.clone(), state.mariadb.clone());
    update::note_version_change(&state).await;
    import::file::spawn_cleanup(state.clone());
    alerts::spawn_evaluator(state.clone());
    if cfg.tls {
        tls::spawn_renewal(state.clone());
    }
    let app = api::router(state).into_make_service_with_connect_info::<SocketAddr>();
    let addr: SocketAddr = format!("{}:{}", cfg.bind, cfg.port)
        .parse()
        .with_context(|| format!("invalid bind address {}:{}", cfg.bind, cfg.port))?;

    let handle = axum_server::Handle::new();
    let h2 = handle.clone();
    tokio::spawn(async move {
        shutdown_signal().await;
        h2.graceful_shutdown(Some(Duration::from_secs(10)));
    });

    if let Some(tls_cfg) = live_tls {
        tracing::info!("mdbpanel listening on https://{addr}");
        axum_server::bind_rustls(addr, tls_cfg).handle(handle).serve(app).await?;
    } else {
        tracing::info!("mdbpanel listening on http://{addr}");
        axum_server::bind(addr).handle(handle).serve(app).await?;
    }
    Ok(())
}

async fn shutdown_signal() {
    use tokio::signal::unix::{signal, SignalKind};
    let mut term = signal(SignalKind::terminate()).expect("signal handler");
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {},
        _ = term.recv() => {},
    }
    tracing::info!("shutting down");
}
