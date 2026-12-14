//! UFW (Ubuntu/Debian) and firewalld (AlmaLinux/RHEL) drivers.

use super::model::{Action, Proto, Rule};
use crate::osinfo::OsFamily;
use anyhow::{anyhow, bail, Context, Result};
use regex::Regex;
use serde::Serialize;
use std::path::Path;
use std::sync::LazyLock;
use tokio::process::Command;

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Backend {
    Ufw,
    Firewalld,
}

impl Backend {
    pub fn for_os(family: OsFamily) -> Self {
        match family {
            OsFamily::Rhel => Self::Firewalld,
            _ => Self::Ufw,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct FwState {
    pub backend: Backend,
    pub installed: bool,
    pub enabled: bool,
    pub default_incoming_allow: bool,
    pub zone: Option<String>,
    pub rules: Vec<Rule>,
}

/// A single reversible change.
#[derive(Debug, Clone, Serialize, serde::Deserialize, PartialEq)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Op {
    Add { rule: Rule },
    Delete { rule: Rule },
    SetEnabled { enabled: bool },
    SetDefaultIncoming { allow: bool },
}

pub async fn run(program: &str, args: &[&str]) -> Result<String> {
    let out = Command::new(program)
        .args(args)
        .env("LANG", "C")
        .env("LC_ALL", "C")
        .output()
        .await
        .with_context(|| format!("running {program}"))?;
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        bail!("{program} {} failed: {}", args.join(" "), err.trim().lines().last().unwrap_or(stdout.trim()));
    }
    Ok(stdout)
}

fn which(bin: &str) -> bool {
    ["/usr/sbin", "/usr/bin", "/sbin", "/bin"].iter().any(|d| Path::new(d).join(bin).exists())
}

/// Comments end up in shell-free argv, but keep them tidy and short anyway.
pub fn clean_comment(c: Option<&str>) -> Option<String> {
    let s: String = c?.chars().filter(|ch| ch.is_ascii_alphanumeric() || " _.,:/@-".contains(*ch)).take(60).collect();
    let s = s.trim().to_string();
    (!s.is_empty()).then_some(s)
}

// =============================================================== UFW

const UFW_RULES: &str = "/etc/ufw/user.rules";
const UFW_RULES6: &str = "/etc/ufw/user6.rules";

fn unhex(s: &str) -> Option<String> {
    let bytes: Option<Vec<u8>> = (0..s.len()).step_by(2).map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok()).collect();
    bytes.and_then(|b| String::from_utf8(b).ok())
}

/// Parse "### tuple ### allow tcp 22 0.0.0.0/0 any 0.0.0.0/0 in comment=535348".
pub fn parse_ufw_tuples(text: &str, v6: bool) -> Vec<Rule> {
    text.lines()
        .filter_map(|l| l.strip_prefix("### tuple ### "))
        .filter_map(|t| {
            let f: Vec<&str> = t.split_whitespace().collect();
            if f.len() < 7 || f[6] != "in" {
                return None; // outgoing/routed rules are not managed here
            }
            let action = match f[0] {
                "allow" => Action::Allow,
                "deny" => Action::Deny,
                "reject" => Action::Reject,
                "limit" => Action::Limit,
                _ => return None,
            };
            let proto = match f[1] {
                "tcp" => Proto::Tcp,
                "udp" => Proto::Udp,
                _ => Proto::Any,
            };
            // Application profiles (`allow OpenSSH`) use the "dapp/sapp" fields; skip.
            if f[2].chars().any(|c| c.is_ascii_alphabetic()) && f[2] != "any" {
                return None;
            }
            let any = |s: &str| s == "any" || s == "0.0.0.0/0" || s == "::/0";
            let comment = t.split(" comment=").nth(1).and_then(|h| unhex(h.split_whitespace().next().unwrap_or("")));
            Some(Rule {
                action,
                proto,
                port: (!any(f[2])).then(|| f[2].to_string()),
                source: (!any(f[5])).then(|| f[5].to_string()),
                comment,
                service: None,
                v4: !v6,
                v6,
            })
        })
        .collect()
}

/// Merge IPv4 and IPv6 copies of "from anywhere" rules into one logical rule.
pub fn merge_families(v4: Vec<Rule>, v6: Vec<Rule>) -> Vec<Rule> {
    let mut out = v4;
    for r in v6 {
        let same = |o: &Rule| o.action == r.action && o.proto == r.proto && o.port == r.port && o.source == r.source;
        if let Some(existing) = out.iter_mut().find(|o| same(o)) {
            existing.v6 = true;
        } else {
            out.push(r);
        }
    }
    out
}

fn ufw_rule_args(rule: &Rule) -> Result<Vec<String>> {
    let mut a = vec![rule.action.as_str().to_string()];
    if rule.proto != Proto::Any {
        a.extend(["proto".into(), rule.proto.as_str().into()]);
    } else if rule.port.as_deref().is_some_and(|p| p.contains([',', ':'])) {
        bail!("Port ranges and lists need a protocol (TCP or UDP)");
    }
    a.extend(["from".into(), rule.source.clone().unwrap_or_else(|| "any".into()), "to".into(), "any".into()]);
    if let Some(p) = &rule.port {
        a.extend(["port".into(), p.clone()]);
    }
    Ok(a)
}

async fn ufw_state() -> Result<FwState> {
    let installed = which("ufw");
    if !installed {
        return Ok(FwState { backend: Backend::Ufw, installed, enabled: false, default_incoming_allow: true, zone: None, rules: vec![] });
    }
    let status = run("ufw", &["status", "verbose"]).await?;
    let enabled = status.lines().any(|l| l.trim() == "Status: active");
    let default_incoming_allow = status
        .lines()
        .find(|l| l.starts_with("Default:"))
        .map(|l| l.contains("allow (incoming)"))
        .unwrap_or(false);
    let v4 = parse_ufw_tuples(&std::fs::read_to_string(UFW_RULES).unwrap_or_default(), false);
    let v6 = parse_ufw_tuples(&std::fs::read_to_string(UFW_RULES6).unwrap_or_default(), true);
    Ok(FwState { backend: Backend::Ufw, installed, enabled, default_incoming_allow, zone: None, rules: merge_families(v4, v6) })
}

async fn ufw_apply(op: &Op) -> Result<()> {
    match op {
        Op::Add { rule } => {
            // Blocking rules go first, otherwise an earlier allow would shadow them.
            let mut args: Vec<String> = if rule.action.permits() { vec![] } else { vec!["insert".into(), "1".into()] };
            args.extend(ufw_rule_args(rule)?);
            if let Some(c) = clean_comment(rule.comment.as_deref()) {
                args.extend(["comment".into(), c]);
            }
            let refs: Vec<&str> = args.iter().map(String::as_str).collect();
            run("ufw", &refs).await?;
        }
        Op::Delete { rule } => {
            let mut args = vec!["--force".to_string(), "delete".into()];
            args.extend(ufw_rule_args(rule)?);
            let refs: Vec<&str> = args.iter().map(String::as_str).collect();
            let out = run("ufw", &refs).await?;
            if out.contains("Could not delete non-existent rule") {
                bail!("Rule not found");
            }
        }
        Op::SetEnabled { enabled } => {
            run("ufw", if *enabled { &["--force", "enable"] } else { &["disable"] }).await?;
        }
        Op::SetDefaultIncoming { allow } => {
            run("ufw", &["default", if *allow { "allow" } else { "deny" }, "incoming"]).await?;
        }
    }
    Ok(())
}

// =============================================================== firewalld

static RE_RICH: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"^rule(?: family="(ipv4|ipv6)")?(?: source address="([^"]+)")?(?: port port="([^"]+)" protocol="(tcp|udp)")?.*?\s(accept|reject|drop)\s*$"#).unwrap()
});

pub fn parse_rich_rule(line: &str) -> Option<Rule> {
    let c = RE_RICH.captures(line.trim())?;
    let family = c.get(1).map(|m| m.as_str());
    Some(Rule {
        action: match &c[5] {
            "accept" => Action::Allow,
            "reject" => Action::Reject,
            _ => Action::Deny,
        },
        proto: match c.get(4).map(|m| m.as_str()) {
            Some("tcp") => Proto::Tcp,
            Some("udp") => Proto::Udp,
            _ => Proto::Any,
        },
        port: c.get(3).map(|m| m.as_str().replace('-', ":")),
        source: c.get(2).map(|m| m.as_str().to_string()),
        comment: None,
        service: None,
        v4: family != Some("ipv6"),
        v6: family != Some("ipv4"),
    })
}

fn rich_rule(rule: &Rule) -> Result<String> {
    let family = match rule.source.as_deref().and_then(super::model::parse_net) {
        Some(ipnet::IpNet::V6(_)) => "ipv6",
        _ => "ipv4",
    };
    let mut s = format!("rule family=\"{family}\"");
    if let Some(src) = &rule.source {
        s.push_str(&format!(" source address=\"{src}\""));
    }
    if let Some(p) = &rule.port {
        if p.contains(',') {
            bail!("firewalld rules take a single port or range");
        }
        if rule.proto == Proto::Any {
            bail!("Choose TCP or UDP for port rules on firewalld");
        }
        s.push_str(&format!(" port port=\"{}\" protocol=\"{}\"", p.replace(':', "-"), rule.proto.as_str()));
    }
    s.push_str(match rule.action {
        Action::Allow | Action::Limit => " accept",
        Action::Reject => " reject",
        Action::Deny => " drop",
    });
    Ok(s)
}

async fn zone() -> Result<String> {
    Ok(run("firewall-cmd", &["--get-default-zone"]).await?.trim().to_string())
}

async fn firewalld_state() -> Result<FwState> {
    let installed = which("firewall-cmd");
    let running = installed && run("firewall-cmd", &["--state"]).await.map(|s| s.trim() == "running").unwrap_or(false);
    if !running {
        return Ok(FwState { backend: Backend::Firewalld, installed, enabled: false, default_incoming_allow: true, zone: None, rules: vec![] });
    }
    let z = zone().await?;
    let zarg = format!("--zone={z}");
    let target = run("firewall-cmd", &["--permanent", &zarg, "--get-target"]).await.unwrap_or_default();
    let mut rules = Vec::new();
    for svc in run("firewall-cmd", &[&zarg, "--list-services"]).await?.split_whitespace() {
        rules.push(Rule { action: Action::Allow, proto: Proto::Any, port: None, source: None, comment: Some(format!("service {svc}")), service: Some(svc.into()), v4: true, v6: true });
    }
    for p in run("firewall-cmd", &[&zarg, "--list-ports"]).await?.split_whitespace() {
        let (port, proto) = p.split_once('/').unwrap_or((p, "tcp"));
        rules.push(Rule {
            action: Action::Allow,
            proto: if proto == "udp" { Proto::Udp } else { Proto::Tcp },
            port: Some(port.replace('-', ":")),
            source: None,
            comment: None,
            service: None,
            v4: true,
            v6: true,
        });
    }
    for line in run("firewall-cmd", &[&zarg, "--list-rich-rules"]).await?.lines() {
        if let Some(r) = parse_rich_rule(line) {
            rules.push(r);
        }
    }
    // firewalld evaluates deny rich rules first, then allows (sourced before plain ports).
    rules.sort_by_key(|r| (r.action.permits(), r.source.is_none()));
    Ok(FwState {
        backend: Backend::Firewalld,
        installed,
        enabled: true,
        default_incoming_allow: target.trim() == "ACCEPT",
        zone: Some(z),
        rules,
    })
}

async fn firewalld_apply(op: &Op) -> Result<()> {
    match op {
        Op::SetEnabled { enabled } => {
            run("systemctl", &[if *enabled { "enable" } else { "disable" }, "--now", "firewalld"]).await?;
            return Ok(());
        }
        _ => {}
    }
    let z = zone().await?;
    let zarg = format!("--zone={z}");
    let (flag, rule) = match op {
        Op::Add { rule } => ("add", rule),
        Op::Delete { rule } => ("remove", rule),
        Op::SetDefaultIncoming { allow } => {
            run("firewall-cmd", &["--permanent", &zarg, &format!("--set-target={}", if *allow { "ACCEPT" } else { "default" })]).await?;
            run("firewall-cmd", &["--reload"]).await?;
            return Ok(());
        }
        Op::SetEnabled { .. } => unreachable!(),
    };
    let arg = if let Some(svc) = &rule.service {
        format!("--{flag}-service={svc}")
    } else if rule.source.is_none() && rule.action.permits() && rule.port.is_some() && rule.proto != Proto::Any {
        format!("--{flag}-port={}/{}", rule.port.as_deref().unwrap_or_default().replace(':', "-"), rule.proto.as_str())
    } else {
        format!("--{flag}-rich-rule={}", rich_rule(rule)?)
    };
    run("firewall-cmd", &["--permanent", &zarg, &arg]).await?;
    run("firewall-cmd", &["--reload"]).await?;
    Ok(())
}

// =============================================================== dispatch

pub async fn state(backend: Backend) -> Result<FwState> {
    match backend {
        Backend::Ufw => ufw_state().await,
        Backend::Firewalld => firewalld_state().await,
    }
}

pub async fn apply(backend: Backend, op: &Op) -> Result<()> {
    match backend {
        Backend::Ufw => ufw_apply(op).await,
        Backend::Firewalld => firewalld_apply(op).await,
    }
    .map_err(|e| anyhow!("{e:#}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const V4: &str = "### tuple ### allow tcp 22 0.0.0.0/0 any 0.0.0.0/0 in comment=535348\n-A ufw-user-input -p tcp --dport 22 -j ACCEPT\n\
### tuple ### allow tcp 3306 0.0.0.0/0 any 203.0.113.10 in\n### tuple ### deny any any 0.0.0.0/0 any 198.51.100.0/24 in\n\
### tuple ### limit tcp 2222 0.0.0.0/0 any 0.0.0.0/0 in\n### tuple ### allow any 53 0.0.0.0/0 any 0.0.0.0/0 out\n";
    const V6: &str = "### tuple ### allow tcp 22 ::/0 any ::/0 in comment=535348\n";

    #[test]
    fn parses_and_merges_ufw() {
        let rules = merge_families(parse_ufw_tuples(V4, false), parse_ufw_tuples(V6, true));
        assert_eq!(rules.len(), 4, "outgoing rule skipped, v6 merged");
        assert_eq!(rules[0].comment.as_deref(), Some("SSH"));
        assert!(rules[0].v4 && rules[0].v6);
        assert_eq!(rules[1].source.as_deref(), Some("203.0.113.10"));
        assert_eq!(rules[2].action, Action::Deny);
        assert_eq!(rules[2].port, None);
        assert_eq!(rules[3].action, Action::Limit);
    }

    #[test]
    fn ufw_args() {
        let r = &parse_ufw_tuples(V4, false)[1];
        assert_eq!(ufw_rule_args(r).unwrap().join(" "), "allow proto tcp from 203.0.113.10 to any port 3306");
        let mut multi = r.clone();
        multi.proto = Proto::Any;
        multi.port = Some("80,443".into());
        assert!(ufw_rule_args(&multi).is_err());
    }

    #[test]
    fn rich_rules_roundtrip() {
        let r = parse_rich_rule(r#"rule family="ipv4" source address="203.0.113.10" port port="3306" protocol="tcp" accept"#).unwrap();
        assert_eq!(r.action, Action::Allow);
        assert_eq!(r.port.as_deref(), Some("3306"));
        assert_eq!(rich_rule(&r).unwrap(), r#"rule family="ipv4" source address="203.0.113.10" port port="3306" protocol="tcp" accept"#);
        let d = parse_rich_rule(r#"rule family="ipv4" source address="198.51.100.0/24" drop"#).unwrap();
        assert_eq!(d.action, Action::Deny);
        assert_eq!(d.port, None);
    }

    #[test]
    fn comments_are_sanitised() {
        assert_eq!(clean_comment(Some("app server; rm -rf /")).as_deref(), Some("app server rm -rf /"));
        assert_eq!(clean_comment(Some("   ")), None);
    }
}
