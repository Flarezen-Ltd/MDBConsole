pub mod alerts;
pub mod auth;
pub mod backups;
pub mod cluster;
pub mod config;
pub mod databases;
pub mod firewall;
pub mod imports;
pub mod jobs;
pub mod mariadb;
pub mod metrics;
pub mod pma;
pub mod policy;
pub mod security;
pub mod tls;
pub mod update;
pub mod system;
pub mod team;
pub mod users;

use crate::state::AppState;
use axum::extract::{ConnectInfo, FromRequestParts};
use axum::http::request::Parts;
use axum::http::{header, HeaderValue};
use axum::routing::{any, get, post};
use axum::Router;
use std::convert::Infallible;
use std::net::{IpAddr, SocketAddr};
use tower_http::set_header::SetResponseHeaderLayer;

pub fn router(state: AppState) -> Router {
    let api = Router::new()
        .route("/health", get(|| async { "ok" }))
        .route("/auth/login", post(auth::login))
        .route("/auth/login/2fa", post(auth::login_2fa))
        .route("/auth/2fa", get(security::twofa_status))
        .route("/auth/2fa/setup", post(security::twofa_setup))
        .route("/auth/2fa/enable", post(security::twofa_enable))
        .route("/auth/2fa/disable", post(security::twofa_disable))
        .route("/auth/2fa/recovery", post(security::twofa_recovery))
        .route("/cluster/replication", get(cluster::replication_status))
        .route("/cluster/token", post(cluster::create_token))
        .route("/cluster/replica/connect", post(cluster::replica_connect))
        .route("/cluster/replica/stop", post(cluster::replica_stop))
        .route("/cluster/replica/start", post(cluster::replica_start))
        .route("/cluster/replica/promote", post(cluster::replica_promote))
        .route("/cluster/primary/revoke", post(cluster::revoke))
        .route("/cluster/galera", get(cluster::galera_status))
        .route("/cluster/galera/bootstrap", post(cluster::galera_bootstrap))
        .route("/cluster/galera/join", post(cluster::galera_join))
        .route("/cluster/galera/leave", post(cluster::galera_leave))
        .route("/cluster/galera/recover", post(cluster::galera_recover))
        .route("/cluster/node/join", post(cluster::node_join))
        .route("/cluster/node/snapshot", get(cluster::node_snapshot))
        .route("/alerts", get(alerts::overview))
        .route("/alerts/history", get(alerts::history))
        .route("/alerts/settings", post(alerts::save_settings))
        .route("/alerts/mute", post(alerts::mute))
        .route("/alerts/channels", post(alerts::channel_create))
        .route("/alerts/channels/test", post(alerts::test_config))
        .route("/alerts/channels/{id}", post(alerts::channel_update).delete(alerts::channel_delete))
        .route("/alerts/channels/{id}/test", post(alerts::test_saved))
        .route("/alerts/channels/{id}/test-edit", post(alerts::test_edit))
        .route("/team/users", get(team::users).post(team::create_user))
        .route("/team/users/{id}", post(team::update_user).delete(team::delete_user))
        .route("/team/users/{id}/password", post(team::reset_password))
        .route("/team/users/{id}/reset-2fa", post(team::reset_2fa))
        .route("/team/users/{id}/revoke-sessions", post(team::revoke_sessions))
        .route("/team/roles", get(team::roles).post(team::create_role))
        .route("/team/roles/{id}", post(team::update_role).delete(team::delete_role))
        .route("/imports", get(imports::overview))
        .route("/imports/inbox", get(imports::inbox))
        .route("/imports/inbox/use", post(imports::use_inbox))
        .route("/imports/uploads", post(imports::create_upload))
        .route("/imports/uploads/{id}", get(imports::get_upload).delete(imports::delete_upload))
        .route("/imports/uploads/{id}/chunk", post(imports::chunk).layer(axum::extract::DefaultBodyLimit::max(17 * 1024 * 1024)))
        .route("/imports/uploads/{id}/scan", post(imports::scan_upload))
        .route("/imports/file", post(imports::start_file))
        .route("/imports/remote/scan", post(imports::remote_scan))
        .route("/imports/remote/start", post(imports::remote_start))
        .route("/imports/{id}", get(imports::detail))
        .route("/imports/{id}/cancel", post(imports::cancel))
        .route("/audit", get(security::audit_list))
        .route("/tls", get(tls::status))
        .route("/tls/issue", post(tls::issue))
        .route("/tls/revert", post(tls::revert))
        .route("/update", get(update::check))
        .route("/update/config", post(update::config))
        .route("/update/seen", post(update::seen))
        .route("/update/apply", post(update::apply))
        .route("/auth/logout", post(auth::logout))
        .route("/auth/me", get(auth::me))
        .route("/auth/password", post(auth::change_password))
        .route("/auth/email", post(auth::set_email))
        .route("/auth/profile", post(auth::update_profile))
        .route("/auth/avatar", post(auth::upload_avatar).delete(auth::delete_avatar))
        .route("/auth/avatar/{id}", get(auth::get_avatar))
        .route("/system/info", get(system::info))
        .route("/jobs", get(jobs::list))
        .route("/jobs/{id}", get(jobs::get))
        .route("/jobs/{id}/logs", get(jobs::logs))
        .route("/jobs/{id}/ws", get(jobs::ws))
        .route("/mariadb/status", get(mariadb::status))
        .route("/mariadb/versions", get(mariadb::versions))
        .route("/mariadb/install", post(mariadb::install))
        .route("/mariadb/uninstall", post(mariadb::uninstall))
        .route("/mariadb/service", post(mariadb::service))
        .route("/mariadb/logs", get(mariadb::logs))
        .route("/mariadb/processlist", get(mariadb::processlist))
        .route("/mariadb/kill", post(mariadb::kill))
        .route("/mariadb/global-status", get(mariadb::global_status))
        .route("/mariadb/innodb-status", get(mariadb::innodb_status))
        .route("/mariadb/slowlog", get(mariadb::slowlog))
        .route("/mariadb/slowlog/settings", post(mariadb::slowlog_settings))
        .route("/mariadb/slowlog/clear", post(mariadb::slowlog_clear))
        .route("/config/variables", get(config::list_variables).post(config::apply_variables))
        .route("/config/recommendations", get(config::recommendations))
        .route("/config/files", get(config::list_files))
        .route("/config/file", get(config::read_file).post(config::save_file))
        .route("/config/history", get(config::history))
        .route("/config/history/{id}", get(config::history_entry))
        .route("/config/history/{id}/revert", post(config::revert))
        .route("/databases", get(databases::list).post(databases::create))
        .route("/databases-meta/charsets", get(databases::charsets))
        .route("/databases/{name}", post(databases::alter))
        .route("/databases/{name}/drop", post(databases::drop))
        .route("/databases/{name}/tables", get(databases::tables))
        .route("/databases/{name}/tables/action", post(databases::table_action))
        .route("/users", get(users::list).post(users::create))
        .route("/users/{user}/{host}", post(users::update).delete(users::drop))
        .route("/users/{user}/{host}/grants", get(users::grants))
        .route("/firewall", get(firewall::status))
        .route("/firewall/rules", post(firewall::add))
        .route("/firewall/rules/delete", post(firewall::delete))
        .route("/firewall/enabled", post(firewall::set_enabled))
        .route("/firewall/default", post(firewall::set_default))
        .route("/firewall/confirm", post(firewall::confirm))
        .route("/firewall/rollback", post(firewall::rollback))
        .route("/firewall/mariadb", get(firewall::mariadb_access))
        .route("/pma", get(pma::status))
        .route("/pma/install", post(pma::install))
        .route("/pma/remove", post(pma::remove))
        .route("/pma/enabled", post(pma::set_enabled))
        .route("/pma/sso", post(pma::sso))
        .route("/pma/signout-all", post(pma::signout_all))
        .route("/backups/key", get(backups::key_status))
        .route("/backups/key/generate", post(backups::key_generate))
        .route("/backups/key/import", post(backups::key_import))
        .route("/backups/destinations", get(backups::dest_list).post(backups::dest_create))
        .route("/backups/destinations/test", post(backups::dest_test))
        .route("/backups/destinations/{id}", post(backups::dest_update).delete(backups::dest_delete))
        .route("/backups/schedules", get(backups::sched_list).post(backups::sched_create))
        .route("/backups/schedules/{id}", post(backups::sched_update).delete(backups::sched_delete))
        .route("/backups/schedules/{id}/run", post(backups::sched_run))
        .route("/backups/run", post(backups::run_once))
        .route("/backups/history", get(backups::history))
        .route("/backups/history/{id}", axum::routing::delete(backups::delete_backup))
        .route("/backups/history/{id}/verify", post(backups::verify))
        .route("/backups/binlogs", get(backups::binlogs))
        .route("/restore/scan", post(backups::restore_scan))
        .route("/restore/catalog", post(backups::restore_catalog))
        .route("/restore/start", post(backups::restore_start))
        .route("/metrics", get(metrics::history))
        .route("/metrics/latest", get(metrics::latest))
        .route_layer(axum::middleware::from_fn_with_state(state.clone(), policy::enforce));

    Router::new()
        .nest("/api", api)
        .route("/pma", any(crate::pma::proxy::handler))
        .route("/pma/{*rest}", any(crate::pma::proxy::handler))
        .fallback(crate::static_files::handler)
        .layer(SetResponseHeaderLayer::overriding(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY")))
        .layer(SetResponseHeaderLayer::overriding(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff")))
        .layer(SetResponseHeaderLayer::overriding(header::REFERRER_POLICY, HeaderValue::from_static("same-origin")))
        .layer(tower_http::compression::CompressionLayer::new())
        .with_state(state)
}

/// Client IP taken from the TCP connection (the panel is not behind a proxy).
pub struct ClientIp(pub IpAddr);

impl<S: Send + Sync> FromRequestParts<S> for ClientIp {
    type Rejection = Infallible;
    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, Self::Rejection> {
        let ip = parts
            .extensions
            .get::<ConnectInfo<SocketAddr>>()
            .map(|c| c.0.ip())
            .unwrap_or(IpAddr::from([127, 0, 0, 1]));
        Ok(ClientIp(ip))
    }
}
