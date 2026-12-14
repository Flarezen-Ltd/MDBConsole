//! The backup recovery key: a post-quantum hybrid age identity
//! (ML-KEM-768 + X25519, `AGE-SECRET-KEY-PQ-1…`). Backups live for years, so
//! they must resist "harvest now, decrypt later".
//!
//! Backups are encrypted to the public recipient, so scheduled backups never
//! need the secret. The secret (shown to the user once) is required to
//! restore, and is standard age — `age -d -i key.txt` works without the panel.

use anyhow::{anyhow, bail, Result};
use age::secrecy::ExposeSecret;
use std::io::{Read, Write};
use std::str::FromStr;

pub fn generate() -> (String, String) {
    let id = age::pq::Identity::generate();
    (id.to_string().expose_secret().to_string(), id.to_public().to_string())
}

pub fn parse_identity(secret: &str) -> Result<age::pq::Identity> {
    let s = secret.trim();
    if !s.starts_with("AGE-SECRET-KEY-PQ-1") {
        bail!("A recovery key starts with AGE-SECRET-KEY-PQ-1");
    }
    age::pq::Identity::from_str(s).map_err(|e| anyhow!("Invalid recovery key: {e}"))
}

pub fn parse_recipient(public: &str) -> Result<age::pq::Recipient> {
    age::pq::Recipient::from_str(public.trim()).map_err(|e| anyhow!("Invalid recipient: {e}"))
}

/// Short id of a recipient, stored unencrypted in S3 so restore can tell
/// "wrong key" apart from "corrupt data".
pub fn key_id(recipient: &str) -> String {
    crate::util::sha256_hex(recipient.trim())[..16].to_string()
}

/// age-encrypt a writer stream to `recipient`.
pub fn encrypt_writer<W: Write>(recipient: &age::pq::Recipient, out: W) -> Result<age::stream::StreamWriter<W>> {
    let enc = age::Encryptor::with_recipients(std::iter::once(recipient as &dyn age::Recipient))?;
    Ok(enc.wrap_output(out)?)
}

pub fn decrypt_reader<R: Read>(identity: &age::pq::Identity, input: R) -> Result<impl Read> {
    let dec = age::Decryptor::new(input)?;
    Ok(dec.decrypt(std::iter::once(identity as &dyn age::Identity))?)
}

pub fn encrypt_bytes(recipient: &age::pq::Recipient, data: &[u8]) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    let mut w = encrypt_writer(recipient, &mut out)?;
    w.write_all(data)?;
    w.finish()?;
    Ok(out)
}

pub fn decrypt_bytes(identity: &age::pq::Identity, data: &[u8]) -> Result<Vec<u8>> {
    let mut r = decrypt_reader(identity, data)?;
    let mut out = Vec::new();
    r.read_to_end(&mut out)?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip() {
        let (secret, public) = generate();
        let id = parse_identity(&secret).unwrap();
        assert_eq!(id.to_public().to_string(), public);
        let r = parse_recipient(&public).unwrap();
        let ct = encrypt_bytes(&r, b"hello backups").unwrap();
        assert_eq!(decrypt_bytes(&id, &ct).unwrap(), b"hello backups");
        let (other, _) = generate();
        assert!(decrypt_bytes(&parse_identity(&other).unwrap(), &ct).is_err());
        assert!(parse_identity("nope").is_err());
        assert_eq!(key_id(&public).len(), 16);
    }
}
