//! Multi-server features: master/replica replication and Galera clustering.
//!
//! Servers are paired with a one-time token generated on the existing node. The token
//! carries the node's panel URL, the SHA-256 of its TLS certificate (so the joining panel
//! can trust a self-signed certificate) and a secret that is accepted exactly once.

pub mod galera;
pub mod replication;

use crate::state::AppState;
use crate::util::{now, random_token, sha256_hex};
use anyhow::{anyhow, bail, Context, Result};
use base64::Engine;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::sync::Arc;

pub const TOKEN_PREFIX: &str = "mdbc1.";
pub const JOIN_TTL_SECS: i64 = 3600;
pub const SNAPSHOT_TTL_SECS: i64 = 900;

#[derive(Debug, Serialize, Deserialize)]
pub struct Token {
    /// Panel base URL of the node that issued the token, e.g. https://203.0.113.5:34567
    pub u: String,
    /// SHA-256 (hex) of that node's TLS certificate.
    pub fp: String,
    /// Secret.
    pub s: String,
    /// "replica" or "galera".
    pub p: String,
}

impl Token {
    pub fn encode(&self) -> String {
        format!("{TOKEN_PREFIX}{}", base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(serde_json::to_vec(self).unwrap_or_default()))
    }

    pub fn decode(s: &str) -> Result<Self> {
        let body = s.trim().strip_prefix(TOKEN_PREFIX).ok_or_else(|| anyhow!("That is not a pairing token (it should start with {TOKEN_PREFIX})"))?;
        let raw = base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(body).context("The pairing token is damaged")?;
        let t: Token = serde_json::from_slice(&raw).context("The pairing token is damaged")?;
        if !t.u.starts_with("https://") || t.fp.len() != 64 {
            bail!("The pairing token is invalid");
        }
        Ok(t)
    }

    pub fn host(&self) -> String {
        let rest = self.u.trim_start_matches("https://");
        let authority = rest.split('/').next().unwrap_or(rest);
        match authority.rfind(':') {
            Some(i) if !authority.ends_with(']') => authority[..i].trim_matches(['[', ']']).to_string(),
            _ => authority.trim_matches(['[', ']']).to_string(),
        }
    }
}

/// SHA-256 of the DER certificate currently served by this panel.
pub fn cert_fingerprint(st: &AppState) -> Result<String> {
    let pem = std::fs::read(st.cfg.tls_dir().join("cert.pem")).context("reading the panel certificate")?;
    let (_, p) = x509_parser::pem::parse_x509_pem(&pem).map_err(|e| anyhow!("parsing certificate: {e}"))?;
    Ok(hex::encode(Sha256::digest(&p.contents)))
}

/// Best guess of this server's public address (first global IPv4).
pub fn guess_address() -> Option<String> {
    let nets = sysinfo::Networks::new_with_refreshed_list().ok()?;
    nets.values()
        .flat_map(|n| n.ip_networks().iter().map(|ip| ip.addr))
        .find_map(|ip| match ip {
            std::net::IpAddr::V4(v4) if !v4.is_loopback() && !v4.is_link_local() && !v4.is_private() => Some(v4.to_string()),
            _ => None,
        })
        .or_else(|| {
            nets.values().flat_map(|n| n.ip_networks().iter().map(|ip| ip.addr)).find_map(|ip| match ip {
                std::net::IpAddr::V4(v4) if !v4.is_loopback() && !v4.is_link_local() => Some(v4.to_string()),
                _ => None,
            })
        })
}

/// Create a one-time pairing token for `purpose`.
pub async fn create_token(st: &AppState, purpose: &str, address: &str) -> Result<String> {
    let host = address.trim();
    if host.is_empty() || host.len() > 253 || !host.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b':')) {
        bail!("Enter this server's public IP address or hostname");
    }
    let secret = random_token::<24>();
    let ts = now();
    sqlx::query("DELETE FROM cluster_tokens WHERE expires_at < ?").bind(ts).execute(&st.db).await?;
    sqlx::query("INSERT INTO cluster_tokens(token_hash, purpose, created_at, expires_at) VALUES(?,?,?,?)")
        .bind(sha256_hex(&secret))
        .bind(purpose)
        .bind(ts)
        .bind(ts + JOIN_TTL_SECS)
        .execute(&st.db)
        .await?;
    let host = if host.contains(':') && !host.starts_with('[') { format!("[{host}]") } else { host.to_string() };
    Ok(Token { u: format!("https://{host}:{}", st.cfg.port), fp: cert_fingerprint(st)?, s: secret, p: purpose.into() }.encode())
}

/// Validate a secret presented by a joining node. `single_use` consumes it.
pub async fn check_secret(st: &AppState, secret: &str, purpose: &str, single_use: bool) -> bool {
    let h = sha256_hex(secret);
    let ts = now();
    if single_use {
        sqlx::query("UPDATE cluster_tokens SET used_at = ? WHERE token_hash = ? AND purpose = ? AND used_at IS NULL AND expires_at > ?")
            .bind(ts)
            .bind(&h)
            .bind(purpose)
            .bind(ts)
            .execute(&st.db)
            .await
            .map(|r| r.rows_affected() == 1)
            .unwrap_or(false)
    } else {
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM cluster_tokens WHERE token_hash = ? AND purpose = ? AND expires_at > ?")
            .bind(&h)
            .bind(purpose)
            .bind(ts)
            .fetch_one(&st.db)
            .await
            .map(|n| n > 0)
            .unwrap_or(false)
    }
}

/// A short-lived ticket that authorises downloading the data snapshot.
pub async fn create_snapshot_ticket(st: &AppState) -> Result<String> {
    let t = random_token::<24>();
    let ts = now();
    sqlx::query("INSERT INTO cluster_tokens(token_hash, purpose, created_at, expires_at) VALUES(?, 'snapshot', ?, ?)")
        .bind(sha256_hex(&t))
        .bind(ts)
        .bind(ts + SNAPSHOT_TTL_SECS)
        .execute(&st.db)
        .await?;
    Ok(t)
}

// ------------------------------------------------------------ pinned HTTPS client

#[derive(Debug)]
struct PinVerifier {
    fp: Vec<u8>,
    provider: Arc<rustls::crypto::CryptoProvider>,
}

impl rustls::client::danger::ServerCertVerifier for PinVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &rustls::pki_types::CertificateDer<'_>,
        _intermediates: &[rustls::pki_types::CertificateDer<'_>],
        _server_name: &rustls::pki_types::ServerName<'_>,
        _ocsp: &[u8],
        _now: rustls::pki_types::UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        if Sha256::digest(end_entity.as_ref()).as_slice() == self.fp.as_slice() {
            Ok(rustls::client::danger::ServerCertVerified::assertion())
        } else {
            Err(rustls::Error::General("the server's certificate does not match the pairing token".into()))
        }
    }

    fn verify_tls12_signature(&self, message: &[u8], cert: &rustls::pki_types::CertificateDer<'_>, dss: &rustls::DigitallySignedStruct) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(message, cert, dss, &self.provider.signature_verification_algorithms)
    }

    fn verify_tls13_signature(&self, message: &[u8], cert: &rustls::pki_types::CertificateDer<'_>, dss: &rustls::DigitallySignedStruct) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(message, cert, dss, &self.provider.signature_verification_algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.provider.signature_verification_algorithms.supported_schemes()
    }
}

/// HTTP client that trusts exactly the certificate named in the token.
pub fn pinned_client(fp_hex: &str, timeout_secs: u64) -> Result<reqwest::Client> {
    let fp = hex::decode(fp_hex).context("bad certificate fingerprint")?;
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let cfg = rustls::ClientConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(PinVerifier { fp, provider }))
        .with_no_client_auth();
    Ok(reqwest::Client::builder()
        .use_preconfigured_tls(cfg)
        .connect_timeout(std::time::Duration::from_secs(15))
        .timeout(std::time::Duration::from_secs(timeout_secs))
        .build()?)
}

// ------------------------------------------------------------ helpers shared by features

/// Allow `ports` (e.g. "3306" or "4567,4568") from one address and remember why.
pub async fn open_ports(st: &AppState, proto: crate::firewall::model::Proto, ports: &str, source: &str, comment: &str) -> Result<()> {
    use crate::firewall::drivers::Op;
    use crate::firewall::model::{Action, Rule};
    let v6 = source.parse::<std::net::IpAddr>().map(|ip| ip.is_ipv6()).unwrap_or(false);
    let rule = Rule { action: Action::Allow, proto, port: Some(ports.into()), source: Some(source.into()), comment: Some(comment.into()), service: None, v4: !v6, v6 };
    let status = st.firewall.status(None).await?;
    if status.state.rules.iter().any(|r| r.id() == rule.id()) {
        return Ok(());
    }
    st.firewall.change(vec![Op::Add { rule }], &format!("Cluster: {comment}"), None).await?;
    Ok(())
}

/// Convert any result row into JSON without knowing its columns in advance.
pub fn row_json(row: &sqlx::mysql::MySqlRow) -> serde_json::Map<String, serde_json::Value> {
    use sqlx::{Column, Row};
    let mut m = serde_json::Map::new();
    for (i, c) in row.columns().iter().enumerate() {
        let v = if let Ok(v) = row.try_get::<Option<i64>, _>(i) {
            v.map(Into::into)
        } else if let Ok(v) = row.try_get::<Option<u64>, _>(i) {
            v.map(Into::into)
        } else if let Ok(v) = row.try_get::<Option<f64>, _>(i) {
            v.and_then(serde_json::Number::from_f64).map(serde_json::Value::Number)
        } else if let Ok(v) = row.try_get::<Option<String>, _>(i) {
            v.map(Into::into)
        } else if let Ok(v) = row.try_get::<Option<Vec<u8>>, _>(i) {
            v.map(|b| String::from_utf8_lossy(&b).to_string().into())
        } else {
            None
        };
        m.insert(c.name().to_string(), v.unwrap_or(serde_json::Value::Null));
    }
    m
}

/// Panel-managed drop-in for cluster settings, next to the main panel config.
pub fn cluster_cnf_path(mdb: &crate::mariadb::MariaDb) -> std::path::PathBuf {
    mdb.panel_cnf_path().with_file_name("91-mdbpanel-cluster.cnf")
}

pub async fn close_ports(st: &AppState, proto: crate::firewall::model::Proto, ports: &str, source: &str, comment: &str) {
    use crate::firewall::drivers::Op;
    use crate::firewall::model::{Action, Rule};
    let v6 = source.parse::<std::net::IpAddr>().map(|ip| ip.is_ipv6()).unwrap_or(false);
    let rule = Rule { action: Action::Allow, proto, port: Some(ports.into()), source: Some(source.into()), comment: Some(comment.into()), service: None, v4: !v6, v6 };
    let _ = st.firewall.change(vec![Op::Delete { rule }], &format!("Cluster: remove {comment}"), None).await;
}

pub fn setting_key_role() -> &'static str {
    "cluster.role"
}

pub async fn role(st: &AppState) -> String {
    crate::db::get_setting(&st.db, setting_key_role()).await.ok().flatten().unwrap_or_else(|| "standalone".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_roundtrip() {
        let t = Token { u: "https://203.0.113.5:34567".into(), fp: "a".repeat(64), s: "secret".into(), p: "replica".into() };
        let enc = t.encode();
        assert!(enc.starts_with(TOKEN_PREFIX));
        let d = Token::decode(&enc).unwrap();
        assert_eq!(d.s, "secret");
        assert_eq!(d.host(), "203.0.113.5");
        assert!(Token::decode("garbage").is_err());
        assert!(Token::decode(&format!("{TOKEN_PREFIX}!!!")).is_err());
        let v6 = Token { u: "https://[2001:db8::1]:443".into(), ..t };
        assert_eq!(v6.host(), "2001:db8::1");
    }
}
