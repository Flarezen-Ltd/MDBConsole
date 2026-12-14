//! Firewall management with lockout protection and timed auto-rollback.

pub mod drivers;
pub mod model;

use anyhow::{anyhow, bail, Result};
use drivers::{Backend, FwState, Op};
use model::{tcp_allowed, Rule};
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use std::net::IpAddr;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Mutex;

pub const CONFIRM_SECS: i64 = 60;
const PENDING_KEY: &str = "firewall.pending";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Pending {
    pub token: String,
    pub deadline: i64,
    pub description: String,
    pub undo: Vec<Op>,
}

#[derive(Clone)]
pub struct Firewall {
    pub backend: Backend,
    db: SqlitePool,
    panel_port: u16,
    pending: Arc<Mutex<Option<Pending>>>,
    /// Serialises all changes.
    lock: Arc<Mutex<()>>,
}

#[derive(Debug, Serialize)]
pub struct ProtectedPort {
    pub port: u16,
    pub label: String,
}

#[derive(Debug, Serialize)]
pub struct Status {
    #[serde(flatten)]
    pub state: FwState,
    pub rules_with_ids: Vec<RuleView>,
    pub protected: Vec<ProtectedPort>,
    pub pending: Option<PendingView>,
    pub client_ip: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct RuleView {
    pub id: String,
    #[serde(flatten)]
    pub rule: Rule,
    /// Opens a protected (SSH/panel) port.
    pub protects: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct PendingView {
    pub token: String,
    pub description: String,
    pub seconds_left: i64,
}

#[derive(Debug, Serialize)]
pub struct ChangeOutcome {
    /// True when the change must be confirmed or it will be rolled back.
    pub needs_confirmation: bool,
    pub token: Option<String>,
    pub seconds: i64,
}

pub async fn ssh_ports() -> Vec<u16> {
    let out = drivers::run("ss", &["-Htlnp"]).await.unwrap_or_default();
    let mut ports: Vec<u16> = out
        .lines()
        .filter(|l| l.contains("\"sshd\""))
        .filter_map(|l| l.split_whitespace().nth(3)?.rsplit(':').next()?.parse().ok())
        .collect();
    ports.sort_unstable();
    ports.dedup();
    if ports.is_empty() {
        ports.push(22);
    }
    ports
}

fn inverse(op: &Op, before: &FwState) -> Op {
    match op {
        Op::Add { rule } => Op::Delete { rule: rule.clone() },
        Op::Delete { rule } => Op::Add { rule: rule.clone() },
        Op::SetEnabled { .. } => Op::SetEnabled { enabled: before.enabled },
        Op::SetDefaultIncoming { .. } => Op::SetDefaultIncoming { allow: before.default_incoming_allow },
    }
}

/// Apply ops to a copy of the state, the way the backend would.
fn simulate(state: &FwState, ops: &[Op]) -> FwState {
    let mut s = state.clone();
    for op in ops {
        match op {
            // Mirrors the drivers: blocking rules are inserted at the top.
            Op::Add { rule } if !rule.action.permits() => s.rules.insert(0, rule.clone()),
            Op::Add { rule } => s.rules.push(rule.clone()),
            Op::Delete { rule } => s.rules.retain(|r| r.id() != rule.id()),
            Op::SetEnabled { enabled } => s.enabled = *enabled,
            Op::SetDefaultIncoming { allow } => s.default_incoming_allow = *allow,
        }
    }
    s
}

impl Firewall {
    pub fn new(backend: Backend, db: SqlitePool, panel_port: u16) -> Self {
        Self { backend, db, panel_port, pending: Default::default(), lock: Default::default() }
    }

    /// On start-up, roll back a change that was never confirmed (e.g. the panel
    /// restarted during the confirmation window).
    pub async fn recover(&self) {
        let Ok(Some(raw)) = crate::db::get_setting(&self.db, PENDING_KEY).await else { return };
        if let Ok(p) = serde_json::from_str::<Pending>(&raw) {
            if !p.undo.is_empty() {
                tracing::warn!("rolling back unconfirmed firewall change: {}", p.description);
                self.run_ops(&p.undo).await.ok();
                crate::db::audit(&self.db, None, None, "firewall.auto_rollback", Some(&format!("{} (after restart)", p.description))).await;
            }
        }
        let _ = sqlx::query("DELETE FROM settings WHERE key = ?").bind(PENDING_KEY).execute(&self.db).await;
    }

    pub async fn protected_ports(&self) -> Vec<ProtectedPort> {
        let mut v: Vec<ProtectedPort> = ssh_ports().await.into_iter().map(|p| ProtectedPort { port: p, label: "SSH".into() }).collect();
        v.push(ProtectedPort { port: self.panel_port, label: "Panel".into() });
        v
    }

    pub async fn status(&self, client_ip: Option<IpAddr>) -> Result<Status> {
        let state = drivers::state(self.backend).await?;
        let protected = self.protected_ports().await;
        let rules_with_ids = state
            .rules
            .iter()
            .map(|r| RuleView {
                id: r.id(),
                protects: protected
                    .iter()
                    .find(|p| r.action.permits() && r.applies_to_tcp() && r.port.is_some() && r.matches_port(p.port))
                    .map(|p| p.label.clone())
                    .or_else(|| (r.service.as_deref() == Some("ssh")).then(|| "SSH".into())),
                rule: r.clone(),
            })
            .collect();
        let pending = self.pending.lock().await.as_ref().map(|p| PendingView {
            token: p.token.clone(),
            description: p.description.clone(),
            seconds_left: (p.deadline - crate::util::now()).max(0),
        });
        Ok(Status { state, rules_with_ids, protected, pending, client_ip: client_ip.map(|i| i.to_string()) })
    }

    async fn run_ops(&self, ops: &[Op]) -> Result<()> {
        for op in ops {
            drivers::apply(self.backend, op).await?;
        }
        Ok(())
    }

    /// Validate, apply and (for risky changes) arm the auto-rollback timer.
    pub async fn change(&self, ops: Vec<Op>, description: &str, client_ip: Option<IpAddr>) -> Result<ChangeOutcome> {
        let _guard = self.lock.lock().await;
        if self.pending.lock().await.is_some() {
            bail!("Confirm or revert the previous firewall change first");
        }
        let before = drivers::state(self.backend).await?;
        if !before.installed {
            bail!("The firewall ({:?}) is not installed", self.backend);
        }
        let after = simulate(&before, &ops);
        let protected = self.protected_ports().await;

        // Hard stop: never cut off the browser that is making the change.
        if let Some(ip) = client_ip.filter(|ip| !ip.is_loopback()) {
            if tcp_allowed(&before.rules, before.default_incoming_allow, before.enabled, self.panel_port, Some(ip))
                && !tcp_allowed(&after.rules, after.default_incoming_allow, after.enabled, self.panel_port, Some(ip))
            {
                bail!("Refused: this change would block your own access to the panel (port {}) from {ip}", self.panel_port);
            }
        }

        // Risky: anything that could cut off SSH/panel access for someone.
        let reduces = |port: u16| {
            tcp_allowed(&before.rules, before.default_incoming_allow, before.enabled, port, None)
                && !tcp_allowed(&after.rules, after.default_incoming_allow, after.enabled, port, None)
        };
        let risky = protected.iter().any(|p| reduces(p.port))
            || ops.iter().any(|o| matches!(o, Op::SetEnabled { enabled: true } | Op::SetDefaultIncoming { allow: false }));

        let mut done: Vec<Op> = Vec::new();
        for op in &ops {
            if let Err(e) = drivers::apply(self.backend, op).await {
                let undo: Vec<Op> = done.iter().rev().map(|o| inverse(o, &before)).collect();
                self.run_ops(&undo).await.ok();
                return Err(anyhow!("{e:#}"));
            }
            done.push(op.clone());
        }

        if !risky {
            return Ok(ChangeOutcome { needs_confirmation: false, token: None, seconds: 0 });
        }
        let undo: Vec<Op> = done.iter().rev().map(|o| inverse(o, &before)).collect();
        let token = crate::util::random_token::<12>();
        let pending = Pending { token: token.clone(), deadline: crate::util::now() + CONFIRM_SECS, description: description.into(), undo };
        crate::db::set_setting(&self.db, PENDING_KEY, &serde_json::to_string(&pending)?).await?;
        *self.pending.lock().await = Some(pending);

        let me = self.clone();
        let t = token.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(CONFIRM_SECS as u64)).await;
            let expired = me.pending.lock().await.as_ref().is_some_and(|p| p.token == t);
            if expired {
                if let Err(e) = me.rollback(&t, true).await {
                    tracing::error!("firewall auto-rollback failed: {e:#}");
                }
            }
        });
        Ok(ChangeOutcome { needs_confirmation: true, token: Some(token), seconds: CONFIRM_SECS })
    }

    pub async fn confirm(&self, token: &str) -> Result<String> {
        let mut p = self.pending.lock().await;
        match p.as_ref() {
            Some(x) if x.token == token => {
                let d = x.description.clone();
                *p = None;
                let _ = sqlx::query("DELETE FROM settings WHERE key = ?").bind(PENDING_KEY).execute(&self.db).await;
                Ok(d)
            }
            _ => bail!("Nothing to confirm — the change may already have been rolled back"),
        }
    }

    pub async fn rollback(&self, token: &str, automatic: bool) -> Result<String> {
        let _guard = self.lock.lock().await;
        let p = {
            let mut g = self.pending.lock().await;
            match g.as_ref() {
                Some(x) if x.token == token => g.take().unwrap(),
                _ => bail!("Nothing to roll back"),
            }
        };
        self.run_ops(&p.undo).await?;
        let _ = sqlx::query("DELETE FROM settings WHERE key = ?").bind(PENDING_KEY).execute(&self.db).await;
        crate::db::audit(&self.db, None, None, if automatic { "firewall.auto_rollback" } else { "firewall.rollback" }, Some(&p.description)).await;
        Ok(p.description)
    }
}

#[cfg(test)]
mod tests {
    use super::model::{Action, Proto};
    use super::*;

    fn st(rules: Vec<Rule>) -> FwState {
        FwState { backend: Backend::Ufw, installed: true, enabled: true, default_incoming_allow: false, zone: None, rules }
    }
    fn allow(port: &str, src: Option<&str>) -> Rule {
        Rule { action: Action::Allow, proto: Proto::Tcp, port: Some(port.into()), source: src.map(Into::into), comment: None, service: None, v4: true, v6: true }
    }

    #[test]
    fn deny_rules_take_precedence() {
        let before = st(vec![allow("37674", None)]);
        let deny = Rule { action: Action::Deny, ..allow("37674", Some("59.153.100.0/24")) };
        let after = simulate(&before, &[Op::Add { rule: deny }]);
        assert!(!tcp_allowed(&after.rules, false, true, 37674, Some("59.153.100.200".parse().unwrap())));
        assert!(tcp_allowed(&after.rules, false, true, 37674, Some("198.51.100.1".parse().unwrap())));
    }

    #[test]
    fn simulate_and_inverse() {
        let before = st(vec![allow("22", None)]);
        let ops = vec![Op::Delete { rule: allow("22", None) }, Op::Add { rule: allow("22", Some("203.0.113.0/24")) }];
        let after = simulate(&before, &ops);
        assert!(!tcp_allowed(&after.rules, false, true, 22, None), "anywhere access removed");
        assert!(tcp_allowed(&after.rules, false, true, 22, Some("203.0.113.9".parse().unwrap())));
        let undo: Vec<Op> = ops.iter().rev().map(|o| inverse(o, &before)).collect();
        let restored = simulate(&after, &undo);
        assert_eq!(restored.rules, before.rules);
    }
}
