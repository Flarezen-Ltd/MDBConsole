//! At-rest encryption for secrets stored in SQLite (S3 credentials, the
//! backup recovery identity) using a per-install master key file.

use anyhow::{anyhow, bail, Context, Result};
use base64::Engine;
use chacha20poly1305::aead::{Aead, Key, KeyInit};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use std::path::{Path, PathBuf};
use std::sync::Arc;

const PREFIX: &str = "v1:";

#[derive(Clone)]
pub struct Secrets {
    cipher: Arc<XChaCha20Poly1305>,
}

impl Secrets {
    /// Load the master key, creating it (0600) on first use.
    pub fn open(path: &Path) -> Result<Self> {
        let key: [u8; 32] = if path.exists() {
            let raw = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
            raw.as_slice().try_into().map_err(|_| anyhow!("{} is corrupt (expected 32 bytes)", path.display()))?
        } else {
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir)?;
            }
            let k = crate::util::random_bytes::<32>();
            std::fs::write(path, k)?;
            crate::config::set_mode(path, 0o600);
            k
        };
        let key = Key::<XChaCha20Poly1305>::from(key);
        Ok(Self { cipher: Arc::new(XChaCha20Poly1305::new(&key)) })
    }

    pub fn default_path(data_dir: &Path) -> PathBuf {
        data_dir.join("master.key")
    }

    pub fn encrypt(&self, plaintext: &str) -> Result<String> {
        let nonce_bytes = crate::util::random_bytes::<24>();
        let nonce = XNonce::from(nonce_bytes);
        let ct = self.cipher.encrypt(&nonce, plaintext.as_bytes()).map_err(|_| anyhow!("encryption failed"))?;
        let mut blob = nonce_bytes.to_vec();
        blob.extend_from_slice(&ct);
        Ok(format!("{PREFIX}{}", base64::engine::general_purpose::STANDARD.encode(blob)))
    }

    pub fn decrypt(&self, stored: &str) -> Result<String> {
        let b64 = stored.strip_prefix(PREFIX).ok_or_else(|| anyhow!("unknown secret format"))?;
        let blob = base64::engine::general_purpose::STANDARD.decode(b64)?;
        if blob.len() < 24 + 16 {
            bail!("secret too short");
        }
        let nonce_arr: [u8; 24] = blob[..24].try_into().unwrap();
        let pt = self
            .cipher
            .decrypt(&XNonce::from(nonce_arr), &blob[24..])
            .map_err(|_| anyhow!("cannot decrypt secret — was master.key replaced?"))?;
        Ok(String::from_utf8(pt)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_and_tamper() {
        let dir = std::env::temp_dir().join(format!("mdbp-secrets-{}", crate::util::random_token::<4>()));
        let path = dir.join("master.key");
        let s = Secrets::open(&path).unwrap();
        let enc = s.encrypt("s3-secret").unwrap();
        assert!(enc.starts_with("v1:"));
        assert_ne!(enc, s.encrypt("s3-secret").unwrap(), "random nonce");
        assert_eq!(s.decrypt(&enc).unwrap(), "s3-secret");
        // Same key file reopens fine.
        assert_eq!(Secrets::open(&path).unwrap().decrypt(&enc).unwrap(), "s3-secret");
        let mut bad = enc.clone();
        bad.pop();
        bad.push('A');
        assert!(s.decrypt(&bad).is_err() || s.decrypt(&bad).unwrap() != "s3-secret");
        std::fs::remove_dir_all(dir).ok();
    }
}
