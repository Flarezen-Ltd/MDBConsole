//! Backend-neutral firewall model and rule evaluation.

use anyhow::{bail, Result};
use ipnet::IpNet;
use serde::{Deserialize, Serialize};
use std::net::IpAddr;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    Allow,
    Deny,
    Reject,
    /// UFW rate-limited allow.
    Limit,
}

impl Action {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Allow => "allow",
            Self::Deny => "deny",
            Self::Reject => "reject",
            Self::Limit => "limit",
        }
    }
    pub fn permits(self) -> bool {
        matches!(self, Self::Allow | Self::Limit)
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Proto {
    Tcp,
    Udp,
    Any,
}

impl Proto {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Tcp => "tcp",
            Self::Udp => "udp",
            Self::Any => "any",
        }
    }
}

/// One logical rule (UFW keeps IPv4/IPv6 copies; we merge them).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Rule {
    pub action: Action,
    pub proto: Proto,
    /// "22", "6000:6010", "80,443" or None for all ports.
    pub port: Option<String>,
    /// CIDR / IP, None = anywhere.
    pub source: Option<String>,
    #[serde(default)]
    pub comment: Option<String>,
    /// firewalld service name (ssh, http...) when the rule is a service.
    #[serde(default)]
    pub service: Option<String>,
    #[serde(default)]
    pub v4: bool,
    #[serde(default)]
    pub v6: bool,
}

impl Rule {
    /// Stable identifier used by the UI to delete a rule.
    pub fn id(&self) -> String {
        crate::util::sha256_hex(&format!(
            "{}|{}|{}|{}|{}",
            self.action.as_str(),
            self.proto.as_str(),
            self.port.as_deref().unwrap_or("*"),
            self.source.as_deref().unwrap_or("*"),
            self.service.as_deref().unwrap_or("")
        ))[..16]
            .to_string()
    }

    pub fn matches_port(&self, port: u16) -> bool {
        match &self.port {
            None => true,
            Some(spec) => spec.split(',').any(|part| match part.split_once(':') {
                Some((a, b)) => match (a.trim().parse::<u16>(), b.trim().parse::<u16>()) {
                    (Ok(a), Ok(b)) => (a..=b).contains(&port),
                    _ => false,
                },
                None => part.trim().parse::<u16>().ok() == Some(port),
            }),
        }
    }

    pub fn matches_source(&self, ip: Option<IpAddr>) -> bool {
        match (&self.source, ip) {
            (None, _) => true,
            // Unknown client IP: only "anywhere" rules are known to match.
            (Some(_), None) => false,
            (Some(src), Some(ip)) => parse_net(src).map(|n| n.contains(&ip)).unwrap_or(false),
        }
    }

    pub fn applies_to_tcp(&self) -> bool {
        matches!(self.proto, Proto::Tcp | Proto::Any)
    }
}

pub fn parse_net(s: &str) -> Option<IpNet> {
    s.parse::<IpNet>().ok().or_else(|| s.parse::<IpAddr>().ok().map(IpNet::from))
}

/// Would a TCP connection from `ip` to `port` be accepted?
/// First matching rule wins, otherwise the default incoming policy applies.
pub fn tcp_allowed(rules: &[Rule], default_allow: bool, enabled: bool, port: u16, ip: Option<IpAddr>) -> bool {
    if !enabled {
        return true;
    }
    for r in rules {
        if r.service.is_none() && r.applies_to_tcp() && r.matches_port(port) && r.matches_source(ip) {
            return r.action.permits();
        }
        // firewalld services: we only know ssh's port.
        if r.service.as_deref() == Some("ssh") && port == 22 && r.matches_source(ip) {
            return r.action.permits();
        }
    }
    default_allow
}

/// Validate a user-entered port spec: single, range (a:b or a-b) or list.
pub fn normalize_port(spec: &str) -> Result<String> {
    let spec = spec.trim().replace('-', ":").replace(' ', "");
    if spec.is_empty() {
        bail!("Port is required");
    }
    let parts: Vec<&str> = spec.split(',').collect();
    if parts.len() > 15 {
        bail!("At most 15 ports per rule");
    }
    for p in &parts {
        let ok = match p.split_once(':') {
            Some((a, b)) => matches!((a.parse::<u16>(), b.parse::<u16>()), (Ok(a), Ok(b)) if a >= 1 && a < b),
            None => matches!(p.parse::<u16>(), Ok(n) if n >= 1),
        };
        if !ok {
            bail!("Invalid port '{p}' — use 3306, 6000:6010 or 80,443");
        }
    }
    Ok(spec)
}

/// Validate a source: IP or CIDR (host bits are normalised away).
pub fn normalize_source(src: &str) -> Result<Option<String>> {
    let s = src.trim();
    if s.is_empty() || s.eq_ignore_ascii_case("any") || s == "0.0.0.0/0" || s == "::/0" {
        return Ok(None);
    }
    match parse_net(s) {
        Some(IpNet::V4(n)) if n.prefix_len() == 32 => Ok(Some(n.addr().to_string())),
        Some(IpNet::V6(n)) if n.prefix_len() == 128 => Ok(Some(n.addr().to_string())),
        Some(n) => Ok(Some(n.trunc().to_string())),
        None => bail!("'{s}' is not a valid IP address or CIDR range"),
    }
}

/// Convert a MariaDB account host pattern to a CIDR when possible
/// ("10.0.0.%" -> 10.0.0.0/24, "10.0.0.0/255.255.255.0" -> 10.0.0.0/24).
pub fn mariadb_host_to_cidr(host: &str) -> Option<String> {
    if let Some((ip, mask)) = host.split_once('/') {
        let ip: std::net::Ipv4Addr = ip.parse().ok()?;
        let mask: std::net::Ipv4Addr = mask.parse().ok()?;
        let prefix = u32::from(mask).leading_ones() as u8;
        return ipnet::Ipv4Net::new(ip, prefix).ok().map(|n| n.trunc().to_string());
    }
    if let Ok(ip) = host.parse::<IpAddr>() {
        return (!ip.is_loopback()).then(|| ip.to_string());
    }
    let octets: Vec<&str> = host.split('.').collect();
    if octets.len() == 4 && octets.last() == Some(&"%") {
        let fixed: Vec<u8> = octets.iter().take_while(|o| **o != "%").map(|o| o.parse().ok()).collect::<Option<_>>()?;
        if octets[fixed.len()..].iter().all(|o| *o == "%") && !fixed.is_empty() {
            let mut addr = [0u8; 4];
            addr[..fixed.len()].copy_from_slice(&fixed);
            return Some(format!("{}/{}", std::net::Ipv4Addr::from(addr), fixed.len() * 8));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(action: Action, port: Option<&str>, source: Option<&str>) -> Rule {
        Rule { action, proto: Proto::Tcp, port: port.map(Into::into), source: source.map(Into::into), comment: None, service: None, v4: true, v6: false }
    }

    #[test]
    fn port_matching() {
        assert!(rule(Action::Allow, Some("22"), None).matches_port(22));
        assert!(rule(Action::Allow, Some("6000:6010"), None).matches_port(6005));
        assert!(rule(Action::Allow, Some("80,443"), None).matches_port(443));
        assert!(!rule(Action::Allow, Some("80,443"), None).matches_port(22));
        assert!(rule(Action::Allow, None, None).matches_port(1));
    }

    #[test]
    fn evaluation_is_first_match() {
        let ip: IpAddr = "203.0.113.10".parse().unwrap();
        let rules = vec![rule(Action::Deny, Some("3306"), Some("203.0.113.0/24")), rule(Action::Allow, Some("3306"), None)];
        assert!(!tcp_allowed(&rules, false, true, 3306, Some(ip)));
        assert!(tcp_allowed(&rules, false, true, 3306, Some("198.51.100.1".parse().unwrap())));
        assert!(!tcp_allowed(&rules, false, true, 22, Some(ip)));
        assert!(tcp_allowed(&rules, false, false, 22, Some(ip)), "disabled firewall allows all");
    }

    #[test]
    fn normalisation() {
        assert_eq!(normalize_port("6000-6010").unwrap(), "6000:6010");
        assert!(normalize_port("0").is_err());
        assert!(normalize_port("22; rm").is_err());
        assert_eq!(normalize_source("10.0.0.7/24").unwrap().as_deref(), Some("10.0.0.0/24"));
        assert_eq!(normalize_source("203.0.113.10/32").unwrap().as_deref(), Some("203.0.113.10"));
        assert_eq!(normalize_source("any").unwrap(), None);
        assert!(normalize_source("evil; ufw disable").is_err());
    }

    #[test]
    fn mariadb_hosts() {
        assert_eq!(mariadb_host_to_cidr("10.0.0.%").as_deref(), Some("10.0.0.0/24"));
        assert_eq!(mariadb_host_to_cidr("10.%.%.%").as_deref(), Some("10.0.0.0/8"));
        assert_eq!(mariadb_host_to_cidr("192.168.1.0/255.255.255.0").as_deref(), Some("192.168.1.0/24"));
        assert_eq!(mariadb_host_to_cidr("203.0.113.10").as_deref(), Some("203.0.113.10"));
        assert_eq!(mariadb_host_to_cidr("localhost"), None);
        assert_eq!(mariadb_host_to_cidr("127.0.0.1"), None);
        assert_eq!(mariadb_host_to_cidr("%"), None);
        assert_eq!(mariadb_host_to_cidr("db.example.com"), None);
    }
}
