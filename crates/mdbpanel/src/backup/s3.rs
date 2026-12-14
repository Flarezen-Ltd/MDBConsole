//! Minimal S3 client (AWS Signature V4) for any S3-compatible storage:
//! AWS, Cloudflare R2, Wasabi, MinIO, Backblaze B2, DigitalOcean Spaces...

use anyhow::{anyhow, bail, Context, Result};
use hmac::{Hmac, KeyInit, Mac};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::time::Duration;

type HmacSha256 = Hmac<Sha256>;
pub const EMPTY_SHA256: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct S3Config {
    /// e.g. https://s3.eu-central-1.amazonaws.com, https://<acct>.r2.cloudflarestorage.com
    pub endpoint: String,
    pub region: String,
    pub bucket: String,
    pub access_key: String,
    pub secret_key: String,
    pub path_style: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ObjectInfo {
    pub key: String,
    pub size: u64,
    pub last_modified: String,
}

#[derive(Clone)]
pub struct S3 {
    cfg: S3Config,
    http: reqwest::Client,
}

fn hmac(key: &[u8], data: &str) -> Vec<u8> {
    let mut m = HmacSha256::new_from_slice(key).expect("hmac key");
    m.update(data.as_bytes());
    m.finalize().into_bytes().to_vec()
}

pub fn sha256_hex(data: &[u8]) -> String {
    hex::encode(Sha256::digest(data))
}

/// RFC 3986 encoding as required by SigV4 (`/` kept in paths when `keep_slash`).
pub fn uri_encode(s: &str, keep_slash: bool) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            b'/' if keep_slash => out.push('/'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// Compute the Authorization header for a request (pure function, testable).
#[allow(clippy::too_many_arguments)]
pub fn sign(
    access_key: &str,
    secret_key: &str,
    region: &str,
    method: &str,
    canonical_uri: &str,
    query: &[(String, String)],
    headers: &[(String, String)],
    payload_hash: &str,
    amz_date: &str,
) -> String {
    let date = &amz_date[..8];
    let mut q: Vec<(String, String)> = query.iter().map(|(k, v)| (uri_encode(k, false), uri_encode(v, false))).collect();
    q.sort();
    let canonical_query = q.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join("&");
    let mut h: Vec<(String, String)> = headers.iter().map(|(k, v)| (k.to_ascii_lowercase(), v.trim().to_string())).collect();
    h.sort();
    let canonical_headers: String = h.iter().map(|(k, v)| format!("{k}:{v}\n")).collect();
    let signed_headers = h.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>().join(";");
    let canonical_request = format!("{method}\n{canonical_uri}\n{canonical_query}\n{canonical_headers}\n{signed_headers}\n{payload_hash}");
    let scope = format!("{date}/{region}/s3/aws4_request");
    let string_to_sign = format!("AWS4-HMAC-SHA256\n{amz_date}\n{scope}\n{}", sha256_hex(canonical_request.as_bytes()));
    let k_date = hmac(format!("AWS4{secret_key}").as_bytes(), date);
    let k_region = hmac(&k_date, region);
    let k_service = hmac(&k_region, "s3");
    let k_signing = hmac(&k_service, "aws4_request");
    let signature = hex::encode(hmac(&k_signing, &string_to_sign));
    format!("AWS4-HMAC-SHA256 Credential={access_key}/{scope}, SignedHeaders={signed_headers}, Signature={signature}")
}

fn amz_now() -> String {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;
    let days = secs.div_euclid(86400);
    let rem = secs.rem_euclid(86400);
    // civil-from-days (Howard Hinnant)
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}{m:02}{d:02}T{:02}{:02}{:02}Z", rem / 3600, (rem % 3600) / 60, rem % 60)
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct ListResult {
    #[serde(default)]
    contents: Vec<ListEntry>,
    #[serde(default)]
    is_truncated: bool,
    next_continuation_token: Option<String>,
}
#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct PrefixResult {
    #[serde(default)]
    common_prefixes: Vec<CommonPrefix>,
    #[serde(default)]
    is_truncated: bool,
    next_continuation_token: Option<String>,
}
#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct CommonPrefix {
    prefix: String,
}
#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct ListEntry {
    key: String,
    size: u64,
    #[serde(default)]
    last_modified: String,
}
#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct InitiateResult {
    upload_id: String,
}

impl S3 {
    pub fn new(cfg: S3Config) -> Result<Self> {
        if !(cfg.endpoint.starts_with("https://") || cfg.endpoint.starts_with("http://")) {
            bail!("Endpoint must start with https:// (or http:// for a local MinIO)");
        }
        if cfg.bucket.is_empty() || !cfg.bucket.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '.') {
            bail!("Invalid bucket name");
        }
        let http = reqwest::Client::builder()
            .user_agent(concat!("mdbpanel/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(15))
            .timeout(Duration::from_secs(600))
            .build()?;
        Ok(Self { cfg, http })
    }

    pub fn bucket(&self) -> &str {
        &self.cfg.bucket
    }

    /// (url, host, canonical_uri) for an object key.
    fn target(&self, key: &str) -> Result<(String, String, String)> {
        let base = reqwest::Url::parse(self.cfg.endpoint.trim_end_matches('/')).context("invalid endpoint URL")?;
        let host_port = match base.port() {
            Some(p) => format!("{}:{p}", base.host_str().unwrap_or_default()),
            None => base.host_str().unwrap_or_default().to_string(),
        };
        let key_path = uri_encode(key, true);
        let (host, path) = if self.cfg.path_style {
            (host_port, format!("/{}/{}", self.cfg.bucket, key_path))
        } else {
            (format!("{}.{host_port}", self.cfg.bucket), format!("/{key_path}"))
        };
        let url = format!("{}://{host}{path}", base.scheme());
        Ok((url, host, path))
    }

    async fn request(&self, method: reqwest::Method, key: &str, query: &[(&str, &str)], body: Vec<u8>, extra: &[(&str, &str)]) -> Result<reqwest::Response> {
        let (url, host, canonical_uri) = self.target(key)?;
        let payload_hash = if body.is_empty() { EMPTY_SHA256.to_string() } else { sha256_hex(&body) };
        let amz_date = amz_now();
        let mut headers: Vec<(String, String)> = vec![
            ("host".into(), host),
            ("x-amz-content-sha256".into(), payload_hash.clone()),
            ("x-amz-date".into(), amz_date.clone()),
        ];
        for (k, v) in extra {
            headers.push((k.to_string(), v.to_string()));
        }
        let q: Vec<(String, String)> = query.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        let auth = sign(&self.cfg.access_key, &self.cfg.secret_key, &self.cfg.region, method.as_str(), &canonical_uri, &q, &headers, &payload_hash, &amz_date);
        let qs = {
            let mut v: Vec<String> = q.iter().map(|(k, v)| if v.is_empty() { uri_encode(k, false) } else { format!("{}={}", uri_encode(k, false), uri_encode(v, false)) }).collect();
            v.sort();
            v.join("&")
        };
        let full = if qs.is_empty() { url } else { format!("{url}?{qs}") };
        // Retry transport failures (DNS hiccups, resets) and 5xx/429 with backoff.
        let mut attempt = 0u32;
        loop {
            let mut req = self.http.request(method.clone(), &full).header("authorization", &auth).body(body.clone());
            for (k, v) in headers.iter().filter(|(k, _)| k != "host") {
                req = req.header(k.as_str(), v.as_str());
            }
            let res = req.send().await;
            let retryable = match &res {
                Ok(r) => r.status().is_server_error() || r.status() == reqwest::StatusCode::TOO_MANY_REQUESTS,
                Err(e) => e.is_connect() || e.is_timeout() || e.is_request(),
            };
            if !retryable || attempt >= 3 {
                return Ok(res?);
            }
            attempt += 1;
            tracing::warn!("S3 {method} {key}: retrying (attempt {attempt}) after {}", match &res { Ok(r) => r.status().to_string(), Err(e) => e.to_string() });
            tokio::time::sleep(Duration::from_millis(500 * 2u64.pow(attempt))).await;
        }
    }

    async fn check(resp: reqwest::Response, what: &str) -> Result<reqwest::Response> {
        if resp.status().is_success() {
            return Ok(resp);
        }
        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        let code = body.split("<Code>").nth(1).and_then(|s| s.split("</Code>").next()).unwrap_or("");
        let msg = body.split("<Message>").nth(1).and_then(|s| s.split("</Message>").next()).unwrap_or("");
        bail!("S3 {what} failed: HTTP {status} {code} {msg}");
    }

    pub async fn put(&self, key: &str, data: Vec<u8>) -> Result<()> {
        let r = self.request(reqwest::Method::PUT, key, &[], data, &[]).await?;
        Self::check(r, &format!("PUT {key}")).await?;
        Ok(())
    }

    pub async fn get(&self, key: &str) -> Result<Vec<u8>> {
        let r = self.request(reqwest::Method::GET, key, &[], vec![], &[]).await?;
        Ok(Self::check(r, &format!("GET {key}")).await?.bytes().await?.to_vec())
    }

    /// Streaming download (for restores).
    pub async fn get_stream(&self, key: &str) -> Result<reqwest::Response> {
        let r = self.request(reqwest::Method::GET, key, &[], vec![], &[]).await?;
        Self::check(r, &format!("GET {key}")).await
    }

    pub async fn delete(&self, key: &str) -> Result<()> {
        let r = self.request(reqwest::Method::DELETE, key, &[], vec![], &[]).await?;
        Self::check(r, &format!("DELETE {key}")).await?;
        Ok(())
    }

    pub async fn list(&self, prefix: &str) -> Result<Vec<ObjectInfo>> {
        let mut out = Vec::new();
        let mut token: Option<String> = None;
        loop {
            let mut q: Vec<(&str, &str)> = vec![("list-type", "2"), ("prefix", prefix)];
            if let Some(t) = &token {
                q.push(("continuation-token", t));
            }
            let r = self.request(reqwest::Method::GET, "", &q, vec![], &[]).await?;
            let body = Self::check(r, "LIST").await?.text().await?;
            let parsed: ListResult = quick_xml::de::from_str(&body).context("parsing S3 list response")?;
            out.extend(parsed.contents.into_iter().map(|e| ObjectInfo { key: e.key, size: e.size, last_modified: e.last_modified }));
            if parsed.is_truncated && parsed.next_continuation_token.is_some() {
                token = parsed.next_continuation_token;
            } else {
                return Ok(out);
            }
        }
    }

    /// "Directories" directly under `prefix` (delimiter `/`).
    pub async fn list_prefixes(&self, prefix: &str) -> Result<Vec<String>> {
        let mut out = Vec::new();
        let mut token: Option<String> = None;
        loop {
            let mut q: Vec<(&str, &str)> = vec![("list-type", "2"), ("prefix", prefix), ("delimiter", "/")];
            if let Some(t) = &token {
                q.push(("continuation-token", t));
            }
            let r = self.request(reqwest::Method::GET, "", &q, vec![], &[]).await?;
            let body = Self::check(r, "LIST").await?.text().await?;
            let parsed: PrefixResult = quick_xml::de::from_str(&body).context("parsing S3 list response")?;
            out.extend(parsed.common_prefixes.into_iter().map(|p| p.prefix));
            if parsed.is_truncated && parsed.next_continuation_token.is_some() {
                token = parsed.next_continuation_token;
            } else {
                return Ok(out);
            }
        }
    }

    pub async fn multipart_start(&self, key: &str) -> Result<String> {
        let r = self.request(reqwest::Method::POST, key, &[("uploads", "")], vec![], &[]).await?;
        let body = Self::check(r, "CreateMultipartUpload").await?.text().await?;
        let parsed: InitiateResult = quick_xml::de::from_str(&body).context("parsing CreateMultipartUpload response")?;
        Ok(parsed.upload_id)
    }

    pub async fn multipart_part(&self, key: &str, upload_id: &str, n: u32, data: Vec<u8>) -> Result<String> {
        let ns = n.to_string();
        let mut last = None;
        // Parts are retried: a flaky network shouldn't kill a 50 GB backup.
        for attempt in 0..4 {
            match self.request(reqwest::Method::PUT, key, &[("partNumber", &ns), ("uploadId", upload_id)], data.clone(), &[]).await {
                Ok(r) if r.status().is_success() => {
                    return r.headers().get("etag").and_then(|v| v.to_str().ok()).map(|s| s.to_string()).ok_or_else(|| anyhow!("UploadPart: no ETag"));
                }
                Ok(r) => last = Some(Self::check(r, &format!("UploadPart {n}")).await.err().unwrap_or_else(|| anyhow!("UploadPart failed"))),
                Err(e) => last = Some(e),
            }
            tokio::time::sleep(Duration::from_secs(2u64.pow(attempt))).await;
        }
        Err(last.unwrap_or_else(|| anyhow!("UploadPart failed")))
    }

    pub async fn multipart_complete(&self, key: &str, upload_id: &str, etags: &[String]) -> Result<()> {
        let mut xml = String::from("<CompleteMultipartUpload>");
        for (i, e) in etags.iter().enumerate() {
            xml.push_str(&format!("<Part><PartNumber>{}</PartNumber><ETag>{}</ETag></Part>", i + 1, e));
        }
        xml.push_str("</CompleteMultipartUpload>");
        let r = self.request(reqwest::Method::POST, key, &[("uploadId", upload_id)], xml.into_bytes(), &[]).await?;
        let body = Self::check(r, "CompleteMultipartUpload").await?.text().await?;
        // S3 can return 200 with an <Error> body.
        if body.contains("<Error>") {
            bail!("CompleteMultipartUpload failed: {body}");
        }
        Ok(())
    }

    pub async fn multipart_abort(&self, key: &str, upload_id: &str) {
        let _ = self.request(reqwest::Method::DELETE, key, &[("uploadId", upload_id)], vec![], &[]).await;
    }

    /// Write, read back and delete a small object.
    pub async fn test(&self, prefix: &str) -> Result<()> {
        let key = format!("{}mdbpanel/.connection-test-{}", prefix, crate::util::random_token::<6>());
        let payload = b"mdbpanel connection test".to_vec();
        self.put(&key, payload.clone()).await.context("write test object")?;
        let back = self.get(&key).await.context("read test object")?;
        self.delete(&key).await.context("delete test object")?;
        if back != payload {
            bail!("read-back content did not match");
        }
        self.list(&format!("{prefix}mdbpanel/")).await.context("list objects")?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// AWS documentation example "GET Object" (s3 sig-v4-header-based-auth).
    #[test]
    fn aws_sigv4_reference_vector() {
        let auth = sign(
            "AKIAIOSFODNN7EXAMPLE",
            "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY",
            "us-east-1",
            "GET",
            "/test.txt",
            &[],
            &[
                ("host".into(), "examplebucket.s3.amazonaws.com".into()),
                ("range".into(), "bytes=0-9".into()),
                ("x-amz-content-sha256".into(), EMPTY_SHA256.into()),
                ("x-amz-date".into(), "20130524T000000Z".into()),
            ],
            EMPTY_SHA256,
            "20130524T000000Z",
        );
        assert!(auth.ends_with("Signature=f0e8bdb87c964420e857bd35b5d6ed310bd44f0170aba48dd91039c6036bdb41"), "{auth}");
        assert!(auth.contains("SignedHeaders=host;range;x-amz-content-sha256;x-amz-date"));
    }

    /// AWS documentation example "GET Bucket (List Objects)" with a query string.
    #[test]
    fn aws_sigv4_query_vector() {
        let auth = sign(
            "AKIAIOSFODNN7EXAMPLE",
            "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY",
            "us-east-1",
            "GET",
            "/",
            &[("max-keys".into(), "2".into()), ("prefix".into(), "J".into())],
            &[
                ("host".into(), "examplebucket.s3.amazonaws.com".into()),
                ("x-amz-content-sha256".into(), EMPTY_SHA256.into()),
                ("x-amz-date".into(), "20130524T000000Z".into()),
            ],
            EMPTY_SHA256,
            "20130524T000000Z",
        );
        assert!(auth.ends_with("Signature=34b48302e7b5fa45bde8084f4b7868a86f0a534bc59db6670ed5711ef69dc6f7"), "{auth}");
    }

    #[test]
    fn encoding_and_addressing() {
        crate::util::install_crypto_provider();
        assert_eq!(uri_encode("a b/c+d", true), "a%20b/c%2Bd");
        assert_eq!(uri_encode("a/b", false), "a%2Fb");
        let s = S3::new(S3Config { endpoint: "https://s3.example.com".into(), region: "us-east-1".into(), bucket: "bk".into(), access_key: "a".into(), secret_key: "b".into(), path_style: true }).unwrap();
        assert_eq!(s.target("x/y.txt").unwrap().0, "https://s3.example.com/bk/x/y.txt");
        let v = S3::new(S3Config { path_style: false, ..s.cfg.clone() }).unwrap();
        assert_eq!(v.target("x").unwrap().0, "https://bk.s3.example.com/x");
        assert!(S3::new(S3Config { bucket: "Bad_Bucket".into(), ..s.cfg.clone() }).is_err());
        assert_eq!(amz_now().len(), 16);
    }
}
