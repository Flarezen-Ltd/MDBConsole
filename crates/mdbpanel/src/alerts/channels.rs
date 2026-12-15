//! Notification channels: email (SMTP), webhook (generic JSON / Slack / Discord) and Telegram.

use anyhow::{anyhow, bail, Context, Result};
use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Config {
    Email(EmailCfg),
    Webhook(WebhookCfg),
    Telegram(TelegramCfg),
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct EmailCfg {
    pub host: String,
    pub port: u16,
    /// "none" | "starttls" | "tls"
    #[serde(default = "starttls")]
    pub security: String,
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub password: String,
    pub from: String,
    pub to: Vec<String>,
}

fn starttls() -> String {
    "starttls".into()
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct WebhookCfg {
    pub url: String,
    /// "json" | "slack" | "discord"
    #[serde(default = "json_fmt")]
    pub format: String,
}

fn json_fmt() -> String {
    "json".into()
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct TelegramCfg {
    pub bot_token: String,
    pub chat_id: String,
}

/// What a channel is asked to deliver.
#[derive(Debug, Clone, Serialize)]
pub struct Message {
    pub rule: String,
    pub severity: String,
    /// firing | reminder | resolved | event | test
    pub status: String,
    pub title: String,
    pub body: String,
    pub host: String,
    pub time: i64,
}

impl Config {
    pub fn kind(&self) -> &'static str {
        match self {
            Config::Email(_) => "email",
            Config::Webhook(_) => "webhook",
            Config::Telegram(_) => "telegram",
        }
    }

    pub fn validate(&self) -> Result<()> {
        match self {
            Config::Email(c) => {
                if c.host.trim().is_empty() || c.port == 0 {
                    bail!("Enter the SMTP server and port");
                }
                if !["none", "starttls", "tls"].contains(&c.security.as_str()) {
                    bail!("Security must be none, starttls or tls");
                }
                valid_addr(&c.from).context("Invalid 'from' address")?;
                if c.to.is_empty() || c.to.len() > 10 {
                    bail!("Add between 1 and 10 recipient addresses");
                }
                for a in &c.to {
                    valid_addr(a).with_context(|| format!("Invalid recipient '{a}'"))?;
                }
            }
            Config::Webhook(c) => {
                let u = reqwest::Url::parse(c.url.trim()).context("The webhook URL is not valid")?;
                if !matches!(u.scheme(), "http" | "https") {
                    bail!("The webhook URL must start with http:// or https://");
                }
                if !["json", "slack", "discord"].contains(&c.format.as_str()) {
                    bail!("Format must be json, slack or discord");
                }
            }
            Config::Telegram(c) => {
                if c.bot_token.trim().is_empty() || c.chat_id.trim().is_empty() {
                    bail!("Enter the bot token and the chat id");
                }
                if !c.bot_token.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b':' | b'_' | b'-')) {
                    bail!("The bot token looks wrong");
                }
            }
        }
        Ok(())
    }

    /// Public description without any secret.
    pub fn public(&self) -> serde_json::Value {
        match self {
            Config::Email(c) => json!({ "host": c.host, "port": c.port, "security": c.security, "username": c.username, "has_password": !c.password.is_empty(), "from": c.from, "to": c.to }),
            Config::Webhook(c) => json!({ "format": c.format, "url_host": reqwest::Url::parse(&c.url).ok().and_then(|u| u.host_str().map(String::from)) }),
            Config::Telegram(c) => json!({ "chat_id": c.chat_id }),
        }
    }

    /// Keep stored secrets when an edit leaves them empty.
    pub fn merge_secrets(&mut self, old: &Config) {
        match (self, old) {
            (Config::Email(n), Config::Email(o)) if n.password.is_empty() => n.password = o.password.clone(),
            (Config::Webhook(n), Config::Webhook(o)) if n.url.trim().is_empty() => n.url = o.url.clone(),
            (Config::Telegram(n), Config::Telegram(o)) if n.bot_token.trim().is_empty() => n.bot_token = o.bot_token.clone(),
            _ => {}
        }
    }

    pub async fn send(&self, m: &Message) -> Result<()> {
        match self {
            Config::Email(c) => send_email(c, m).await,
            Config::Webhook(c) => send_webhook(c, m).await,
            Config::Telegram(c) => send_telegram(c, m).await,
        }
    }
}

fn valid_addr(a: &str) -> Result<()> {
    let a = a.trim();
    let ok = a.len() <= 254 && !a.contains(['\r', '\n', ' ', '<', '>', ',']) && a.split_once('@').is_some_and(|(l, d)| !l.is_empty() && d.contains('.') && !d.starts_with('.') && !d.ends_with('.'));
    if ok { Ok(()) } else { bail!("not an email address") }
}

fn emoji(m: &Message) -> &'static str {
    match (m.status.as_str(), m.severity.as_str()) {
        ("resolved", _) => "✅",
        ("test", _) => "🔔",
        (_, "critical") => "🔴",
        (_, "warning") => "🟠",
        _ => "🔵",
    }
}

fn plain(m: &Message) -> String {
    format!("{} {}\n\n{}\n\nServer: {}\nTime: {}", emoji(m), m.title, m.body, m.host, fmt_time(m.time))
}

pub fn fmt_time(ts: i64) -> String {
    chrono::DateTime::from_timestamp(ts, 0).map(|d| d.format("%Y-%m-%d %H:%M:%S UTC").to_string()).unwrap_or_default()
}

fn http() -> Result<reqwest::Client> {
    Ok(reqwest::Client::builder().user_agent(concat!("mdbpanel/", env!("CARGO_PKG_VERSION"))).connect_timeout(Duration::from_secs(10)).timeout(Duration::from_secs(20)).build()?)
}

async fn send_webhook(c: &WebhookCfg, m: &Message) -> Result<()> {
    let body = match c.format.as_str() {
        "slack" => json!({ "text": plain(m) }),
        "discord" => json!({ "content": plain(m) }),
        _ => json!({ "event": m.rule, "status": m.status, "severity": m.severity, "title": m.title, "message": m.body, "host": m.host, "time": m.time }),
    };
    let res = http()?.post(c.url.trim()).json(&body).send().await.context("could not reach the webhook")?;
    if !res.status().is_success() {
        bail!("the webhook answered HTTP {}", res.status());
    }
    Ok(())
}

async fn send_telegram(c: &TelegramCfg, m: &Message) -> Result<()> {
    let url = format!("https://api.telegram.org/bot{}/sendMessage", c.bot_token.trim());
    let res = http()?.post(url).json(&json!({ "chat_id": c.chat_id.trim(), "text": plain(m), "disable_web_page_preview": true })).send().await.context("could not reach Telegram")?;
    if !res.status().is_success() {
        let t = res.text().await.unwrap_or_default();
        let d = serde_json::from_str::<serde_json::Value>(&t).ok().and_then(|v| v["description"].as_str().map(String::from)).unwrap_or(t);
        bail!("Telegram refused the message: {d}");
    }
    Ok(())
}

// ------------------------------------------------------------ SMTP (minimal client)

trait Io: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Io for T {}

struct Smtp {
    io: Box<dyn Io>,
    buf: Vec<u8>,
}

impl Smtp {
    async fn reply(&mut self) -> Result<(u16, String)> {
        let mut all = String::new();
        loop {
            let line = loop {
                if let Some(i) = self.buf.windows(2).position(|w| w == b"\r\n") {
                    let l = String::from_utf8_lossy(&self.buf[..i]).to_string();
                    self.buf.drain(..i + 2);
                    break l;
                }
                let mut chunk = [0u8; 1024];
                let n = tokio::time::timeout(Duration::from_secs(20), self.io.read(&mut chunk)).await.context("the mail server stopped answering")??;
                if n == 0 {
                    bail!("the mail server closed the connection");
                }
                self.buf.extend_from_slice(&chunk[..n]);
                if self.buf.len() > 64 * 1024 {
                    bail!("unexpected data from the mail server");
                }
            };
            let code: u16 = line.get(..3).and_then(|c| c.parse().ok()).ok_or_else(|| anyhow!("unexpected reply: {line}"))?;
            all.push_str(&line);
            all.push('\n');
            if line.as_bytes().get(3) != Some(&b'-') {
                return Ok((code, all));
            }
        }
    }

    async fn cmd(&mut self, line: &str, ok: &[u16]) -> Result<String> {
        self.io.write_all(line.as_bytes()).await?;
        self.io.write_all(b"\r\n").await?;
        self.io.flush().await?;
        let (code, text) = self.reply().await?;
        if !ok.contains(&code) {
            bail!("the mail server said: {}", text.trim());
        }
        Ok(text)
    }
}

fn tls_connector() -> tokio_rustls::TlsConnector {
    let mut roots = rustls::RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let cfg = rustls::ClientConfig::builder_with_provider(provider).with_safe_default_protocol_versions().expect("tls versions").with_root_certificates(roots).with_no_client_auth();
    tokio_rustls::TlsConnector::from(Arc::new(cfg))
}

fn header_safe(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).collect::<String>().chars().take(200).collect()
}

async fn send_email(c: &EmailCfg, m: &Message) -> Result<()> {
    let tcp = tokio::time::timeout(Duration::from_secs(15), tokio::net::TcpStream::connect((c.host.trim(), c.port))).await.context("connecting to the mail server timed out")?.with_context(|| format!("cannot connect to {}:{}", c.host, c.port))?;
    let server_name = rustls::pki_types::ServerName::try_from(c.host.trim().to_string()).map_err(|_| anyhow!("invalid mail server name"))?;
    let mut s = Smtp { io: if c.security == "tls" { Box::new(tls_connector().connect(server_name.clone(), tcp).await.context("TLS handshake with the mail server failed")?) } else { Box::new(tcp) }, buf: Vec::new() };
    let (code, text) = s.reply().await?;
    if code != 220 {
        bail!("the mail server refused the connection: {}", text.trim());
    }
    let me = crate::cluster::guess_address().map(|a| format!("[{a}]")).unwrap_or_else(|| "mdbpanel.local".into());
    s.cmd(&format!("EHLO {me}"), &[250]).await?;
    if c.security == "starttls" {
        s.cmd("STARTTLS", &[220]).await?;
        let stream = s.io;
        s.io = Box::new(tls_connector().connect(server_name, stream).await.context("TLS handshake with the mail server failed")?);
        s.buf.clear();
        s.cmd(&format!("EHLO {me}"), &[250]).await?;
    }
    if !c.username.is_empty() {
        let token = base64::engine::general_purpose::STANDARD.encode(format!("\0{}\0{}", c.username, c.password));
        s.cmd(&format!("AUTH PLAIN {token}"), &[235]).await.context("the mail server rejected the login")?;
    }
    s.cmd(&format!("MAIL FROM:<{}>", c.from.trim()), &[250]).await?;
    for r in &c.to {
        s.cmd(&format!("RCPT TO:<{}>", r.trim()), &[250, 251]).await?;
    }
    s.cmd("DATA", &[354]).await?;
    let subject = format!("[{}] {}", if m.status == "resolved" { "RESOLVED".to_string() } else { m.severity.to_uppercase() }, header_safe(&m.title));
    let msg = format!(
        "From: DB Server Manager <{}>\r\nTo: {}\r\nSubject: =?UTF-8?B?{}?=\r\nDate: {}\r\nMIME-Version: 1.0\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Transfer-Encoding: base64\r\n\r\n{}\r\n.",
        c.from.trim(),
        c.to.iter().map(|t| t.trim()).collect::<Vec<_>>().join(", "),
        base64::engine::general_purpose::STANDARD.encode(subject),
        chrono::DateTime::from_timestamp(m.time, 0).map(|d| d.to_rfc2822()).unwrap_or_default(),
        wrap76(&base64::engine::general_purpose::STANDARD.encode(plain(m))),
    );
    // The body is base64, so no line can start with "." and end the message early.
    s.cmd(&msg, &[250]).await?;
    let _ = s.cmd("QUIT", &[221]).await;
    Ok(())
}

fn wrap76(s: &str) -> String {
    s.as_bytes().chunks(76).map(|c| String::from_utf8_lossy(c).to_string()).collect::<Vec<_>>().join("\r\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_configs() {
        let ok = Config::Email(EmailCfg { host: "smtp.example.com".into(), port: 587, security: "starttls".into(), from: "a@example.com".into(), to: vec!["b@example.com".into()], ..Default::default() });
        assert!(ok.validate().is_ok());
        let bad_to = Config::Email(EmailCfg { host: "h".into(), port: 25, security: "none".into(), from: "a@example.com".into(), to: vec!["x\r\nBcc: evil@example.com".into()], ..Default::default() });
        assert!(bad_to.validate().is_err());
        assert!(Config::Webhook(WebhookCfg { url: "ftp://x".into(), format: "json".into() }).validate().is_err());
        assert!(Config::Webhook(WebhookCfg { url: "https://hooks.example.com/x".into(), format: "slack".into() }).validate().is_ok());
        assert!(Config::Telegram(TelegramCfg { bot_token: "123:abc".into(), chat_id: "42".into() }).validate().is_ok());
        assert!(Config::Telegram(TelegramCfg { bot_token: "1/../x".into(), chat_id: "42".into() }).validate().is_err());
    }

    #[test]
    fn public_view_hides_secrets() {
        let c = Config::Email(EmailCfg { host: "h".into(), port: 25, password: "secret".into(), ..Default::default() });
        assert!(!c.public().to_string().contains("secret"));
        let w = Config::Webhook(WebhookCfg { url: "https://hooks.example.com/T000/B000/xyz".into(), format: "slack".into() });
        assert!(!w.public().to_string().contains("xyz"));
    }

    #[test]
    fn subject_cannot_inject_headers() {
        assert_eq!(header_safe("a\r\nBcc: x"), "aBcc: x");
    }
}
