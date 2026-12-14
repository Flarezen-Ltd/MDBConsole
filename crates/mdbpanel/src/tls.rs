use crate::config::{set_mode, Config};
use anyhow::{Context, Result};
use std::path::PathBuf;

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
