use crate::auth::LoginLimiter;
use crate::backup::Backups;
use crate::config::Config;
use crate::firewall::Firewall;
use crate::jobs::JobManager;
use crate::mariadb::MariaDb;
use crate::osinfo::OsInfo;
use crate::pma::Pma;
use sqlx::SqlitePool;
use std::sync::Arc;

#[derive(Clone)]
pub struct AppState {
    pub cfg: Arc<Config>,
    pub db: SqlitePool,
    pub jobs: JobManager,
    pub os: Arc<OsInfo>,
    pub limiter: Arc<LoginLimiter>,
    pub mariadb: MariaDb,
    pub firewall: Firewall,
    pub pma: Pma,
    pub backups: Backups,
}
