use super::ClientIp;
use crate::auth::AuthUser;
use crate::db::audit;
use crate::error::{ApiError, ApiResult};
use crate::firewall::drivers::Op;
use crate::firewall::model::{self, Action, Proto, Rule};
use crate::firewall::{ChangeOutcome, Status};
use crate::state::AppState;
use axum::extract::State;
use axum::Json;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

fn bad(e: anyhow::Error) -> ApiError {
    ApiError::bad_request(format!("{e:#}"))
}

fn client(ip: std::net::IpAddr) -> Option<std::net::IpAddr> {
    // IPv4-mapped IPv6 → IPv4 so CIDR checks work.
    Some(match ip {
        std::net::IpAddr::V6(v6) => v6.to_ipv4_mapped().map(std::net::IpAddr::V4).unwrap_or(ip),
        v4 => v4,
    })
}

pub async fn status(State(st): State<AppState>, _u: AuthUser, ClientIp(ip): ClientIp) -> ApiResult<Json<Status>> {
    Ok(Json(st.firewall.status(client(ip)).await?))
}

#[derive(Deserialize)]
pub struct AddReq {
    action: Action,
    proto: Proto,
    port: Option<String>,
    source: Option<String>,
    comment: Option<String>,
}

pub async fn add(State(st): State<AppState>, u: AuthUser, ClientIp(ip): ClientIp, Json(req): Json<AddReq>) -> ApiResult<Json<ChangeOutcome>> {
    let port = match req.port.as_deref().map(str::trim).filter(|p| !p.is_empty()) {
        Some(p) => Some(model::normalize_port(p).map_err(bad)?),
        None => None,
    };
    let source = model::normalize_source(req.source.as_deref().unwrap_or("")).map_err(bad)?;
    if port.is_none() && source.is_none() {
        return Err(ApiError::bad_request("Specify a port, a source address, or both"));
    }
    let v6 = source.as_deref().and_then(model::parse_net).map(|n| matches!(n, ipnet::IpNet::V6(_)));
    let rule = Rule {
        action: req.action,
        proto: req.proto,
        port,
        source,
        comment: crate::firewall::drivers::clean_comment(req.comment.as_deref()),
        service: None,
        v4: v6 != Some(true),
        v6: v6 != Some(false),
    };
    let current = st.firewall.status(None).await?;
    if current.state.rules.iter().any(|r| r.id() == rule.id()) {
        return Err(ApiError::conflict("An identical rule already exists"));
    }
    let desc = describe("Add", &rule);
    let out = st.firewall.change(vec![Op::Add { rule }], &desc, client(ip)).await.map_err(bad)?;
    audit(&st.db, Some(u.id), Some(&ip.to_string()), "firewall.add", Some(&desc)).await;
    Ok(Json(out))
}

fn describe(verb: &str, r: &Rule) -> String {
    format!(
        "{verb} {} {}{} from {}",
        r.action.as_str(),
        r.port.as_deref().map(|p| format!("port {p}")).or_else(|| r.service.as_ref().map(|s| format!("service {s}"))).unwrap_or_else(|| "all ports".into()),
        if r.proto == Proto::Any { String::new() } else { format!("/{}", r.proto.as_str()) },
        r.source.as_deref().unwrap_or("anywhere")
    )
}

#[derive(Deserialize)]
pub struct DeleteReq {
    id: String,
}

pub async fn delete(State(st): State<AppState>, u: AuthUser, ClientIp(ip): ClientIp, Json(req): Json<DeleteReq>) -> ApiResult<Json<ChangeOutcome>> {
    let current = st.firewall.status(None).await?;
    let rule = current.state.rules.into_iter().find(|r| r.id() == req.id).ok_or_else(|| ApiError::not_found("Rule not found"))?;
    let desc = describe("Delete", &rule);
    let out = st.firewall.change(vec![Op::Delete { rule }], &desc, client(ip)).await.map_err(bad)?;
    audit(&st.db, Some(u.id), Some(&ip.to_string()), "firewall.delete", Some(&desc)).await;
    Ok(Json(out))
}

#[derive(Deserialize)]
pub struct EnabledReq {
    enabled: bool,
}

pub async fn set_enabled(State(st): State<AppState>, u: AuthUser, ClientIp(ip): ClientIp, Json(req): Json<EnabledReq>) -> ApiResult<Json<ChangeOutcome>> {
    let desc = if req.enabled { "Enable firewall" } else { "Disable firewall" };
    let out = st.firewall.change(vec![Op::SetEnabled { enabled: req.enabled }], desc, client(ip)).await.map_err(bad)?;
    audit(&st.db, Some(u.id), Some(&ip.to_string()), "firewall.enabled", Some(desc)).await;
    Ok(Json(out))
}

#[derive(Deserialize)]
pub struct DefaultReq {
    allow: bool,
}

pub async fn set_default(State(st): State<AppState>, u: AuthUser, ClientIp(ip): ClientIp, Json(req): Json<DefaultReq>) -> ApiResult<Json<ChangeOutcome>> {
    let desc = if req.allow { "Default incoming policy: allow" } else { "Default incoming policy: deny" };
    let out = st.firewall.change(vec![Op::SetDefaultIncoming { allow: req.allow }], desc, client(ip)).await.map_err(bad)?;
    audit(&st.db, Some(u.id), Some(&ip.to_string()), "firewall.default", Some(desc)).await;
    Ok(Json(out))
}

#[derive(Deserialize)]
pub struct TokenReq {
    token: String,
}

pub async fn confirm(State(st): State<AppState>, u: AuthUser, ClientIp(ip): ClientIp, Json(req): Json<TokenReq>) -> ApiResult<Json<Value>> {
    let d = st.firewall.confirm(&req.token).await.map_err(bad)?;
    audit(&st.db, Some(u.id), Some(&ip.to_string()), "firewall.confirm", Some(&d)).await;
    Ok(Json(json!({ "ok": true })))
}

pub async fn rollback(State(st): State<AppState>, _u: AuthUser, Json(req): Json<TokenReq>) -> ApiResult<Json<Value>> {
    st.firewall.rollback(&req.token, false).await.map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Serialize)]
pub struct HostSuggestion {
    user: String,
    host: String,
    cidr: Option<String>,
    allowed: bool,
}

#[derive(Serialize)]
pub struct MariaDbAccess {
    port: u16,
    open_to_anyone: bool,
    rules: Vec<crate::firewall::RuleView>,
    hosts: Vec<HostSuggestion>,
}

/// Which remote MariaDB accounts can actually reach port 3306.
pub async fn mariadb_access(State(st): State<AppState>, _u: AuthUser) -> ApiResult<Json<MariaDbAccess>> {
    let status = st.firewall.status(None).await?;
    let s = &status.state;
    let allowed = |ip: Option<std::net::IpAddr>| model::tcp_allowed(&s.rules, s.default_incoming_allow, s.enabled, 3306, ip);
    let mut hosts = Vec::new();
    if let Ok(accounts) = crate::mariadb::accounts::list(&st.mariadb).await {
        for a in accounts.into_iter().filter(|a| !a.protected) {
            if matches!(a.host.as_str(), "localhost" | "127.0.0.1" | "::1") {
                continue;
            }
            let cidr = model::mariadb_host_to_cidr(&a.host);
            let probe = cidr.as_deref().and_then(model::parse_net).map(|n| n.network());
            hosts.push(HostSuggestion { allowed: probe.map(|ip| allowed(Some(ip))).unwrap_or(false), user: a.user, host: a.host, cidr });
        }
    }
    let rules = status
        .rules_with_ids
        .into_iter()
        .filter(|r| r.rule.applies_to_tcp() && r.rule.port.is_some() && r.rule.matches_port(3306))
        .collect();
    Ok(Json(MariaDbAccess { port: 3306, open_to_anyone: allowed(None), rules, hosts }))
}
