use crate::state::AppState;
use anyhow::{bail, Result};

pub async fn join(_st: &AppState, _caller: std::net::IpAddr) -> Result<serde_json::Value> {
    bail!("Galera is not available yet")
}
