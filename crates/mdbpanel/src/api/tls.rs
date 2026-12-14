use super::ClientIp;
use crate::auth::AuthUser;
use crate::db::audit;
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use crate::tls;
use axum::extract::State;
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};

const JOB_KIND: &str = "tls.issue";

pub async fn status(State(st): State<AppState>, _u: AuthUser) -> ApiResult<Json<Value>> {
    let cert = std::fs::read(st.cfg.tls_dir().join("cert.pem")).ok().and_then(|p| tls::read_cert_info(&p).ok());
    let managed = tls::managed(&st.db).await;
    let job = st.jobs.running_of_kind(JOB_KIND).await?;
    let mode = match (&cert, &managed) {
        (Some(c), _) if c.self_signed => "self-signed",
        (Some(_), Some(_)) => "letsencrypt",
        (Some(_), None) => "custom",
        (None, _) => "none",
    };
    Ok(Json(json!({
        "enabled": st.cfg.tls,
        "mode": mode,
        "cert": cert,
        "domain": managed.as_ref().map(|m| &m.domain),
        "email": managed.as_ref().map(|m| &m.email),
        "staging": managed.as_ref().map(|m| m.staging),
        "last_error": crate::db::get_setting(&st.db, "tls.last_error").await?.filter(|e| !e.is_empty()),
        "port": st.cfg.port,
        "active_job": job,
    })))
}

#[derive(Deserialize)]
pub struct IssueReq {
    domain: String,
    email: String,
    #[serde(default)]
    staging: bool,
}

pub async fn issue(State(st): State<AppState>, u: AuthUser, ClientIp(ip): ClientIp, Json(req): Json<IssueReq>) -> ApiResult<Json<Value>> {
    if !st.cfg.tls {
        return Err(ApiError::bad_request("The panel runs without TLS (dev mode)"));
    }
    let domain = req.domain.trim().to_lowercase();
    let email = req.email.trim().to_string();
    if !tls::valid_domain(&domain) {
        return Err(ApiError::bad_request("Enter a domain name that points to this server (IP addresses can't get certificates)"));
    }
    if !email.contains('@') || email.len() > 200 || email.contains(char::is_whitespace) {
        return Err(ApiError::bad_request("Enter a valid contact email — Let's Encrypt sends expiry warnings there"));
    }
    let st2 = st.clone();
    let (d2, e2) = (domain.clone(), email.clone());
    let id = st
        .jobs
        .spawn(JOB_KIND, &format!("Issue certificate for {domain}"), true, move |ctx| async move {
            tls::issue(&st2, &ctx, &d2, &e2, req.staging).await
        })
        .await
        .map_err(|e| ApiError::conflict(e.to_string()))?;
    audit(&st.db, Some(u.id), Some(&ip.to_string()), "tls.issue", Some(&domain)).await;
    Ok(Json(json!({ "job_id": id })))
}

pub async fn revert(State(st): State<AppState>, u: AuthUser, ClientIp(ip): ClientIp) -> ApiResult<Json<Value>> {
    tls::revert_to_self_signed(&st.cfg, &st.tls).await.map_err(|e| ApiError::bad_request(format!("{e:#}")))?;
    tls::forget_managed(&st.db).await;
    audit(&st.db, Some(u.id), Some(&ip.to_string()), "tls.revert", None).await;
    Ok(Json(json!({ "ok": true })))
}
