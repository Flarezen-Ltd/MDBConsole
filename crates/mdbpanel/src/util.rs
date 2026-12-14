use sha2::{Digest, Sha256};

/// Current unix timestamp in seconds.
pub fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Cryptographically secure random bytes.
pub fn random_bytes<const N: usize>() -> [u8; N] {
    let mut buf = [0u8; N];
    getrandom::fill(&mut buf).expect("OS RNG unavailable");
    buf
}

/// Random hex token (2*N chars).
pub fn random_token<const N: usize>() -> String {
    hex::encode(random_bytes::<N>())
}

/// Human friendly random password: unambiguous alphanumerics.
pub fn random_password(len: usize) -> String {
    const CHARSET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnpqrstuvwxyz23456789";
    let mut out = String::with_capacity(len);
    while out.len() < len {
        for b in random_bytes::<64>() {
            // rejection sampling to avoid modulo bias
            let limit = 256 - (256 % CHARSET.len());
            if (b as usize) < limit {
                out.push(CHARSET[b as usize % CHARSET.len()] as char);
                if out.len() == len {
                    break;
                }
            }
        }
    }
    out
}

pub fn sha256_hex(input: &str) -> String {
    hex::encode(Sha256::digest(input.as_bytes()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn password_has_requested_length_and_charset() {
        let p = random_password(20);
        assert_eq!(p.len(), 20);
        assert!(p.chars().all(|c| c.is_ascii_alphanumeric()));
        assert_ne!(p, random_password(20));
    }
}

/// rustls needs a process-wide crypto provider before any TLS client is built.
pub fn install_crypto_provider() {
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();
}
