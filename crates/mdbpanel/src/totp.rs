//! RFC 6238 time-based one-time passwords (SHA-1, 6 digits, 30 s) plus the tiny
//! base32 codec authenticator apps expect.

use hmac::{Hmac, KeyInit, Mac};
use sha1::Sha1;

const ALPHABET: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
pub const STEP_SECS: i64 = 30;

pub fn base32_encode(data: &[u8]) -> String {
    let mut out = String::new();
    let (mut buf, mut bits) = (0u32, 0u32);
    for &b in data {
        buf = (buf << 8) | b as u32;
        bits += 8;
        while bits >= 5 {
            out.push(ALPHABET[((buf >> (bits - 5)) & 31) as usize] as char);
            bits -= 5;
        }
    }
    if bits > 0 {
        out.push(ALPHABET[((buf << (5 - bits)) & 31) as usize] as char);
    }
    out
}

pub fn base32_decode(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let (mut buf, mut bits) = (0u32, 0u32);
    for c in s.chars().filter(|c| !c.is_whitespace() && *c != '=') {
        let v = ALPHABET.iter().position(|&a| a as char == c.to_ascii_uppercase())? as u32;
        buf = (buf << 5) | v;
        bits += 5;
        if bits >= 8 {
            out.push((buf >> (bits - 8)) as u8);
            bits -= 8;
        }
    }
    Some(out)
}

pub fn new_secret() -> String {
    base32_encode(&crate::util::random_bytes::<20>())
}

fn hotp(key: &[u8], counter: u64) -> u32 {
    let mut mac = <Hmac<Sha1> as KeyInit>::new_from_slice(key).expect("hmac accepts any key length");
    mac.update(&counter.to_be_bytes());
    let h = mac.finalize().into_bytes();
    let off = (h[h.len() - 1] & 0x0f) as usize;
    let bin = u32::from_be_bytes([h[off] & 0x7f, h[off + 1], h[off + 2], h[off + 3]]);
    bin % 1_000_000
}

pub fn code_at(secret_b32: &str, step: i64) -> Option<String> {
    let key = base32_decode(secret_b32)?;
    Some(format!("{:06}", hotp(&key, step.max(0) as u64)))
}

/// Accepts the previous, current and next 30 s window. Returns the matching step so
/// callers can refuse to accept the same code twice (`step` must exceed `last_step`).
pub fn verify(secret_b32: &str, code: &str, now: i64, last_step: i64) -> Option<i64> {
    let code = code.trim().replace(' ', "");
    if code.len() != 6 || !code.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let cur = now / STEP_SECS;
    (cur - 1..=cur + 1)
        .filter(|s| *s > last_step)
        .find(|s| code_at(secret_b32, *s).is_some_and(|c| constant_eq(c.as_bytes(), code.as_bytes())))
}

fn constant_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

pub fn otpauth_uri(secret: &str, account: &str, issuer: &str) -> String {
    let enc = |s: &str| {
        s.bytes()
            .map(|b| match b {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
                _ => format!("%{b:02X}"),
            })
            .collect::<String>()
    };
    format!(
        "otpauth://totp/{}:{}?secret={secret}&issuer={}&algorithm=SHA1&digits=6&period=30",
        enc(issuer),
        enc(account),
        enc(issuer)
    )
}

pub fn qr_svg(data: &str) -> Option<String> {
    let code = qrcode::QrCode::new(data.as_bytes()).ok()?;
    Some(
        code.render::<qrcode::render::svg::Color>()
            .min_dimensions(200, 200)
            .quiet_zone(true)
            .dark_color(qrcode::render::svg::Color("#0b1f17"))
            .light_color(qrcode::render::svg::Color("#ffffff"))
            .build(),
    )
}

/// Ten random characters grouped as `xxxxx-xxxxx` (no look-alike letters).
pub fn recovery_code() -> String {
    const CH: &[u8] = b"abcdefghjkmnpqrstuvwxyz23456789";
    let r = crate::util::random_bytes::<10>();
    let s: String = r.iter().map(|b| CH[*b as usize % CH.len()] as char).collect();
    format!("{}-{}", &s[..5], &s[5..])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc6238_vectors() {
        // RFC 6238 appendix B, SHA-1 secret "12345678901234567890", last 6 digits of the 8-digit values.
        let secret = base32_encode(b"12345678901234567890");
        assert_eq!(code_at(&secret, 59 / 30).unwrap(), "287082");
        assert_eq!(code_at(&secret, 1111111109 / 30).unwrap(), "081804");
        assert_eq!(code_at(&secret, 20000000000i64 / 30).unwrap(), "353130");
    }

    #[test]
    fn base32_roundtrip() {
        for n in 0..40 {
            let data: Vec<u8> = (0..n as u8).collect();
            assert_eq!(base32_decode(&base32_encode(&data)).unwrap(), data);
        }
        assert_eq!(base32_encode(b"foobar"), "MZXW6YTBOI");
        assert!(base32_decode("not*base32").is_none());
    }

    #[test]
    fn verify_window_and_replay() {
        let secret = base32_encode(b"12345678901234567890");
        let now = 1111111109;
        let step = now / 30;
        let c = code_at(&secret, step).unwrap();
        assert_eq!(verify(&secret, &c, now, 0), Some(step));
        // same code again is rejected once the step is recorded
        assert_eq!(verify(&secret, &c, now, step), None);
        // neighbouring window accepted, far-away window not
        assert_eq!(verify(&secret, &code_at(&secret, step - 1).unwrap(), now, 0), Some(step - 1));
        assert_eq!(verify(&secret, &code_at(&secret, step + 5).unwrap(), now, 0), None);
        assert_eq!(verify(&secret, "12345", now, 0), None);
        assert_eq!(verify(&secret, "abcdef", now, 0), None);
    }

    #[test]
    fn uri_and_qr() {
        let u = otpauth_uri("ABC", "admin", "DB Server Manager");
        assert!(u.starts_with("otpauth://totp/DB%20Server%20Manager:admin?secret=ABC"));
        assert!(qr_svg(&u).unwrap().contains("<svg"));
    }
}
