use crate::config::{set_mode, Config};
use anyhow::{anyhow, bail, Context, Result};
use axum_server::tls_rustls::RustlsConfig;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

/// Returns (cert, key) paths, generating a self-signed certificate when missing.
pub fn ensure_self_signed(cfg: &Config) -> Result<(PathBuf, PathBuf)> {
    let dir = cfg.tls_dir();
    let cert = dir.join("cert.pem");
    let key = dir.join("key.pem");
    if cert.exists() && key.exists() {
        return Ok((cert, key));
    }
    std::fs::create_dir_all(&dir)?;
    let host = sysinfo::System::host_name().unwrap_or_else(|_| "mdbpanel".into());
    let mut names = vec![host, "localhost".to_string()];
    names.extend(local_ips());
    let ck = rcgen::generate_simple_self_signed(names).context("generating self-signed cert")?;
    std::fs::write(&cert, ck.cert.pem())?;
    std::fs::write(&key, ck.signing_key.serialize_pem())?;
    set_mode(&key, 0o600);
    tracing::info!("generated self-signed TLS certificate in {}", dir.display());
    Ok((cert, key))
}

fn local_ips() -> Vec<String> {
    let Ok(nets) = sysinfo::Networks::new_with_refreshed_list() else { return vec![] };
    nets.values()
        .flat_map(|n| n.ip_networks().iter().map(|ip| ip.addr.to_string()))
        .filter(|ip| !ip.starts_with("fe80"))
        .collect()
}

// ------------------------------------------------------------ certificate info

#[derive(Debug, Clone, serde::Serialize)]
pub struct CertInfo {
    pub subject: String,
    pub issuer: String,
    pub not_after: i64,
    pub names: Vec<String>,
    pub self_signed: bool,
}

pub fn read_cert_info(cert_pem: &[u8]) -> Result<CertInfo> {
    let (_, pem) = x509_parser::pem::parse_x509_pem(cert_pem).map_err(|e| anyhow!("parsing certificate PEM: {e}"))?;
    let cert = pem.parse_x509().map_err(|e| anyhow!("parsing certificate: {e}"))?;
    let names = cert
        .subject_alternative_name()
        .ok()
        .flatten()
        .map(|san| {
            san.value
                .general_names
                .iter()
                .filter_map(|n| match n {
                    x509_parser::extensions::GeneralName::DNSName(d) => Some(d.to_string()),
                    x509_parser::extensions::GeneralName::IPAddress(ip) => match ip.len() {
                        4 => Some(format!("{}.{}.{}.{}", ip[0], ip[1], ip[2], ip[3])),
                        _ => None,
                    },
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default();
    Ok(CertInfo {
        subject: cert.subject().to_string(),
        issuer: cert.issuer().to_string(),
        not_after: cert.validity().not_after.timestamp(),
        names,
        self_signed: cert.subject() == cert.issuer(),
    })
}

// ------------------------------------------------------------ runtime state

/// Shared TLS state: the live rustls config (so a renewed certificate is picked up
/// without a restart) and HTTP-01 challenge responses while an order is in flight.
#[derive(Clone, Default)]
pub struct TlsState {
    pub live: Option<RustlsConfig>,
    pub challenges: Arc<Mutex<HashMap<String, String>>>,
}

impl TlsState {
    pub async fn reload(&self, cfg: &Config) -> Result<()> {
        if let Some(live) = &self.live {
            let dir = cfg.tls_dir();
            live.reload_from_pem_file(dir.join("cert.pem"), dir.join("key.pem")).await?;
        }
        Ok(())
    }
}

/// Replace the served certificate with a fresh self-signed one.
pub async fn revert_to_self_signed(cfg: &Config, state: &TlsState) -> Result<()> {
    let dir = cfg.tls_dir();
    let _ = std::fs::remove_file(dir.join("cert.pem"));
    let _ = std::fs::remove_file(dir.join("key.pem"));
    ensure_self_signed(cfg)?;
    state.reload(cfg).await
}

pub fn valid_domain(d: &str) -> bool {
    let d = d.trim();
    d.len() <= 253
        && d.contains('.')
        && d.parse::<std::net::IpAddr>().is_err()
        && d.split('.').all(|l| {
            !l.is_empty() && l.len() <= 63 && !l.starts_with('-') && !l.ends_with('-') && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
}

const SETTING_DOMAIN: &str = "tls.domain";
const SETTING_EMAIL: &str = "tls.email";
const SETTING_STAGING: &str = "tls.staging";
const SETTING_ERROR: &str = "tls.last_error";
const SETTING_ACCOUNT: &str = "tls.acme_account";

pub struct Managed {
    pub domain: String,
    pub email: String,
    pub staging: bool,
}

pub async fn managed(db: &sqlx::SqlitePool) -> Option<Managed> {
    let domain = crate::db::get_setting(db, SETTING_DOMAIN).await.ok().flatten()?;
    Some(Managed {
        domain,
        email: crate::db::get_setting(db, SETTING_EMAIL).await.ok().flatten().unwrap_or_default(),
        staging: crate::db::get_setting(db, SETTING_STAGING).await.ok().flatten().as_deref() == Some("1"),
    })
}

pub async fn forget_managed(db: &sqlx::SqlitePool) {
    for k in [SETTING_DOMAIN, SETTING_EMAIL, SETTING_STAGING, SETTING_ERROR] {
        let _ = sqlx::query("DELETE FROM settings WHERE key = ?").bind(k).execute(db).await;
    }
}

// ------------------------------------------------------------ Let's Encrypt (HTTP-01)

/// Answers `/.well-known/acme-challenge/<token>` on port 80 for the duration of an order.
async fn challenge_server(challenges: Arc<Mutex<HashMap<String, String>>>) -> Result<tokio::sync::oneshot::Sender<()>> {
    use axum::extract::Path;
    use axum::http::StatusCode;
    let listener = tokio::net::TcpListener::bind(("0.0.0.0", 80))
        .await
        .context("cannot listen on port 80 (is another web server using it?)")?;
    let app = axum::Router::new().route(
        "/.well-known/acme-challenge/{token}",
        axum::routing::get(move |Path(token): Path<String>| {
            let challenges = challenges.clone();
            async move {
                match challenges.lock().unwrap().get(&token) {
                    Some(v) => (StatusCode::OK, v.clone()),
                    None => (StatusCode::NOT_FOUND, String::new()),
                }
            }
        }),
    );
    let (tx, rx) = tokio::sync::oneshot::channel::<()>();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).with_graceful_shutdown(async move { let _ = rx.await; }).await;
    });
    Ok(tx)
}

fn acme_rule() -> crate::firewall::model::Rule {
    use crate::firewall::model::{Action, Proto, Rule};
    Rule {
        action: Action::Allow,
        proto: Proto::Tcp,
        port: Some("80".into()),
        source: None,
        comment: Some("mdbpanel-acme".into()),
        service: None,
        v4: true,
        v6: true,
    }
}

/// Issue (or renew) a certificate for `domain` and start serving it immediately.
pub async fn issue(st: &crate::state::AppState, ctx: &crate::jobs::JobCtx, domain: &str, email: &str, staging: bool) -> Result<()> {
    use instant_acme::{Account, AccountCredentials, AuthorizationStatus, ChallengeType, Identifier, LetsEncrypt, NewAccount, NewOrder, OrderStatus, RetryPolicy};

    if !valid_domain(domain) {
        bail!("'{domain}' is not a valid domain name (IP addresses can't get Let's Encrypt certificates)");
    }
    ctx.step(5, "Preparing port 80 for the HTTP-01 challenge").await;
    // Open port 80 temporarily when our own firewall would block it.
    let rule = acme_rule();
    let mut opened = false;
    if let Ok(status) = st.firewall.status(None).await {
        if !status.state.rules.iter().any(|r| r.id() == rule.id()) {
            use crate::firewall::drivers::Op;
            match st.firewall.change(vec![Op::Add { rule: rule.clone() }], "Temporary: Let's Encrypt validation", None).await {
                Ok(_) => {
                    opened = true;
                    ctx.log("Opened port 80 in the firewall for the validation").await;
                }
                Err(e) => ctx.log(&format!("Could not open port 80 automatically: {e:#}")).await,
            }
        }
    }
    let result = issue_inner(st, ctx, domain, email, staging).await;
    if opened {
        use crate::firewall::drivers::Op;
        let _ = st.firewall.change(vec![Op::Delete { rule }], "Remove temporary ACME rule", None).await;
        ctx.log("Closed port 80 again").await;
    }
    st.tls.challenges.lock().unwrap().clear();
    match &result {
        Ok(()) => {
            let _ = sqlx::query("DELETE FROM settings WHERE key = ?").bind(SETTING_ERROR).execute(&st.db).await;
        }
        Err(e) => {
            let _ = crate::db::set_setting(&st.db, SETTING_ERROR, &format!("{e:#}")).await;
        }
    }
    return result;

    async fn issue_inner(st: &crate::state::AppState, ctx: &crate::jobs::JobCtx, domain: &str, email: &str, staging: bool) -> Result<()> {
        let stop = challenge_server(st.tls.challenges.clone()).await?;
        let r = order(st, ctx, domain, email, staging).await;
        let _ = stop.send(());
        r
    }

    async fn order(st: &crate::state::AppState, ctx: &crate::jobs::JobCtx, domain: &str, email: &str, staging: bool) -> Result<()> {
        let dir_url = if staging { LetsEncrypt::Staging } else { LetsEncrypt::Production }.url().to_owned();
        let acct_key = format!("{SETTING_ACCOUNT}.{}", if staging { "staging" } else { "prod" });
        ctx.step(15, "Contacting Let's Encrypt").await;
        let existing = match crate::db::get_setting(&st.db, &acct_key).await? {
            Some(enc) => serde_json::from_str::<AccountCredentials>(&st.secrets.decrypt(&enc)?).ok(),
            None => None,
        };
        let account = match existing {
            Some(c) => Account::builder()?.from_credentials(c).await?,
            None => {
                let contact = format!("mailto:{email}");
                let contacts = [contact.as_str()];
                let (account, creds) = Account::builder()?
                    .create(
                        &NewAccount { contact: if email.is_empty() { &[] } else { &contacts }, terms_of_service_agreed: true, only_return_existing: false },
                        dir_url,
                        None,
                    )
                    .await?;
                crate::db::set_setting(&st.db, &acct_key, &st.secrets.encrypt(&serde_json::to_string(&creds)?)?).await?;
                ctx.log("Created a Let's Encrypt account").await;
                account
            }
        };

        ctx.step(30, &format!("Requesting a certificate for {domain}")).await;
        let ids = [Identifier::Dns(domain.to_string())];
        let mut order = account.new_order(&NewOrder::new(&ids)).await?;
        let mut auths = order.authorizations();
        while let Some(a) = auths.next().await {
            let mut authz = a?;
            match authz.status {
                AuthorizationStatus::Valid => continue,
                AuthorizationStatus::Pending => {}
                other => bail!("authorization is {other:?}"),
            }
            let mut ch = authz.challenge(ChallengeType::Http01).ok_or_else(|| anyhow!("Let's Encrypt offered no HTTP-01 challenge"))?;
            let token = ch.token.clone();
            let value = ch.key_authorization().as_str().to_string();
            st.tls.challenges.lock().unwrap().insert(token, value);
            ctx.step(45, &format!("Validating http://{domain}/ (port 80 must reach this server)")).await;
            ch.set_ready().await?;
        }
        drop(auths);
        let status = order.poll_ready(&RetryPolicy::default()).await;
        if !matches!(status, Ok(OrderStatus::Ready)) {
            let mut reasons = Vec::new();
            let mut auths = order.authorizations();
            while let Some(Ok(mut a)) = auths.next().await {
                let _ = a.refresh().await;
                for c in &a.challenges {
                    if let Some(p) = &c.error {
                        reasons.push(p.detail.clone().or_else(|| p.r#type.clone()).unwrap_or_default());
                    }
                }
            }
            let why = if reasons.is_empty() { status.map(|s| format!("order ended in state {s:?}")).unwrap_or_else(|e| e.to_string()) } else { reasons.join("; ") };
            bail!("Let's Encrypt could not validate {domain}: {why}\nCheck that the domain's DNS points to this server and that port 80 is reachable from the internet.");
        }
        ctx.step(75, "Issuing the certificate").await;
        let key_pem = order.finalize().await?;
        let chain = order.poll_certificate(&RetryPolicy::default()).await?;
        let info = read_cert_info(chain.as_bytes())?;

        ctx.step(90, "Installing the certificate").await;
        let dir = st.cfg.tls_dir();
        let (cert_new, key_new) = (dir.join("cert.pem.new"), dir.join("key.pem.new"));
        std::fs::write(&cert_new, &chain)?;
        std::fs::write(&key_new, &key_pem)?;
        set_mode(&key_new, 0o600);
        std::fs::rename(&key_new, dir.join("key.pem"))?;
        std::fs::rename(&cert_new, dir.join("cert.pem"))?;
        st.tls.reload(&st.cfg).await?;
        // Only remember the domain once it actually works, so a typo can't break renewals.
        crate::db::set_setting(&st.db, SETTING_DOMAIN, domain).await?;
        crate::db::set_setting(&st.db, SETTING_EMAIL, email).await?;
        crate::db::set_setting(&st.db, SETTING_STAGING, if staging { "1" } else { "0" }).await?;
        ctx.log(&format!("Certificate issued by {} valid until {}", info.issuer, chrono::DateTime::from_timestamp(info.not_after, 0).map(|d| d.to_rfc3339()).unwrap_or_default())).await;
        Ok(())
    }
}

/// Daily check: renew managed certificates that expire within 30 days.
pub fn spawn_renewal(st: crate::state::AppState) {
    tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(120)).await;
        loop {
            if let Some(m) = managed(&st.db).await {
                let due = match std::fs::read(st.cfg.tls_dir().join("cert.pem")).ok().and_then(|p| read_cert_info(&p).ok()) {
                    Some(info) => info.not_after - crate::util::now() < 30 * 86400,
                    None => true,
                };
                if due {
                    tracing::info!("renewing certificate for {}", m.domain);
                    let st2 = st.clone();
                    let spawned = st
                        .jobs
                        .spawn("tls.issue", &format!("Renew certificate for {}", m.domain), true, move |ctx| async move {
                            issue(&st2, &ctx, &m.domain, &m.email, m.staging).await
                        })
                        .await;
                    if let Err(e) = spawned {
                        tracing::warn!("certificate renewal not started: {e}");
                    }
                }
            }
            tokio::time::sleep(std::time::Duration::from_secs(24 * 3600)).await;
        }
    });
}
