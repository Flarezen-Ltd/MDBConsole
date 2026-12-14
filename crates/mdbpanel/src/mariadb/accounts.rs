//! Database user accounts: hosts, passwords, privileges, SSL, limits, locking.

use super::sqlutil::{account, ident, is_protected_user, is_system_schema, validate_db_name, validate_host, validate_password, validate_privileges, validate_user};
use super::MariaDb;
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use sqlx::mysql::MySqlRow;
use sqlx::Row;
use std::collections::BTreeMap;

fn s(r: &MySqlRow, c: &str) -> Option<String> {
    r.try_get::<Option<String>, _>(c).ok().flatten()
}
fn n(r: &MySqlRow, c: &str) -> i64 {
    r.try_get::<i64, _>(c)
        .or_else(|_| r.try_get::<u64, _>(c).map(|v| v as i64))
        .or_else(|_| r.try_get::<i32, _>(c).map(i64::from))
        .or_else(|_| r.try_get::<u32, _>(c).map(i64::from))
        .unwrap_or(0)
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Limits {
    #[serde(default)]
    pub max_user_connections: i64,
    #[serde(default)]
    pub max_connections_per_hour: i64,
    #[serde(default)]
    pub max_queries_per_hour: i64,
    #[serde(default)]
    pub max_updates_per_hour: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Grant {
    /// "*" for global, otherwise a database name.
    pub database: String,
    pub privileges: Vec<String>,
    #[serde(default)]
    pub grant_option: bool,
}

#[derive(Debug, Serialize)]
pub struct Account {
    pub user: String,
    pub host: String,
    pub plugin: String,
    pub locked: bool,
    pub password_expired: bool,
    pub require_ssl: bool,
    pub is_role: bool,
    pub protected: bool,
    pub limits: Limits,
    pub grants: Vec<Grant>,
    /// Table/column/routine level grants we don't model, shown read-only.
    pub other_grants: Vec<String>,
}

pub async fn list(mdb: &MariaDb) -> Result<Vec<Account>> {
    let pool = mdb.pool().await?;
    // mysql.global_priv (10.4+) is the source of truth; the mysql.user view lacks
    // account_locked on newer versions. Keys may be absent, hence COALESCE.
    let users = sqlx::query(
        "SELECT User, Host,
                COALESCE(JSON_VALUE(Priv, '$.plugin'), '') AS plugin,
                IF(JSON_VALUE(Priv, '$.account_locked') = 'true', 'Y', 'N') AS account_locked,
                IF(JSON_VALUE(Priv, '$.password_last_changed') = '0', 'Y', 'N') AS password_expired,
                IF(COALESCE(JSON_VALUE(Priv, '$.ssl_type'), '0') IN ('0', '-1'), '', 'ANY') AS ssl_type,
                IF(JSON_VALUE(Priv, '$.is_role') = 'true', 'Y', 'N') AS is_role,
                CAST(COALESCE(JSON_VALUE(Priv, '$.max_user_connections'), 0) AS SIGNED) AS max_user_connections,
                CAST(COALESCE(JSON_VALUE(Priv, '$.max_connections'), 0) AS SIGNED) AS max_connections,
                CAST(COALESCE(JSON_VALUE(Priv, '$.max_questions'), 0) AS SIGNED) AS max_questions,
                CAST(COALESCE(JSON_VALUE(Priv, '$.max_updates'), 0) AS SIGNED) AS max_updates
         FROM mysql.global_priv ORDER BY User, Host",
    )
    .fetch_all(&pool)
    .await
    .context("reading mysql.user")?;

    // grantee -> (database -> (privs, grant_option))
    let mut grants: BTreeMap<String, BTreeMap<String, (Vec<String>, bool)>> = BTreeMap::new();
    for r in sqlx::query("SELECT GRANTEE, PRIVILEGE_TYPE, IS_GRANTABLE FROM information_schema.USER_PRIVILEGES").fetch_all(&pool).await? {
        let (Some(g), Some(p)) = (s(&r, "GRANTEE"), s(&r, "PRIVILEGE_TYPE")) else { continue };
        let e = grants.entry(g).or_default().entry("*".into()).or_default();
        if p != "USAGE" {
            e.0.push(p);
        }
        e.1 |= s(&r, "IS_GRANTABLE").as_deref() == Some("YES");
    }
    for r in sqlx::query("SELECT GRANTEE, TABLE_SCHEMA, PRIVILEGE_TYPE, IS_GRANTABLE FROM information_schema.SCHEMA_PRIVILEGES").fetch_all(&pool).await? {
        let (Some(g), Some(db), Some(p)) = (s(&r, "GRANTEE"), s(&r, "TABLE_SCHEMA"), s(&r, "PRIVILEGE_TYPE")) else { continue };
        let e = grants.entry(g).or_default().entry(db.replace("\\_", "_")).or_default();
        e.0.push(p);
        e.1 |= s(&r, "IS_GRANTABLE").as_deref() == Some("YES");
    }
    let mut other: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for r in sqlx::query(
        "SELECT GRANTEE, CONCAT(PRIVILEGE_TYPE, ' ON ', TABLE_SCHEMA, '.', TABLE_NAME) AS g FROM information_schema.TABLE_PRIVILEGES
         UNION ALL SELECT GRANTEE, CONCAT(PRIVILEGE_TYPE, ' (', COLUMN_NAME, ') ON ', TABLE_SCHEMA, '.', TABLE_NAME) FROM information_schema.COLUMN_PRIVILEGES",
    )
    .fetch_all(&pool)
    .await?
    {
        if let (Some(g), Some(t)) = (s(&r, "GRANTEE"), s(&r, "g")) {
            other.entry(g).or_default().push(t);
        }
    }

    Ok(users
        .iter()
        .map(|r| {
            let user = s(r, "User").unwrap_or_default();
            let host = s(r, "Host").unwrap_or_default();
            let grantee = format!("'{user}'@'{host}'");
            let mut g: Vec<Grant> = grants
                .remove(&grantee)
                .unwrap_or_default()
                .into_iter()
                .filter(|(db, (p, go))| !p.is_empty() || (*go && db == "*"))
                .map(|(database, (mut privileges, grant_option))| {
                    if is_all(&privileges, database == "*") {
                        privileges = vec!["ALL".into()];
                    }
                    Grant { database, privileges, grant_option }
                })
                .collect();
            g.sort_by(|a, b| (a.database != "*").cmp(&(b.database != "*")).then(a.database.cmp(&b.database)));
            Account {
                protected: is_protected_user(&user),
                plugin: s(r, "plugin").unwrap_or_default(),
                locked: s(r, "account_locked").as_deref() == Some("Y"),
                password_expired: s(r, "password_expired").as_deref() == Some("Y"),
                require_ssl: !s(r, "ssl_type").unwrap_or_default().is_empty(),
                is_role: s(r, "is_role").as_deref() == Some("Y"),
                limits: Limits {
                    max_user_connections: n(r, "max_user_connections"),
                    max_connections_per_hour: n(r, "max_connections"),
                    max_queries_per_hour: n(r, "max_questions"),
                    max_updates_per_hour: n(r, "max_updates"),
                },
                grants: g,
                other_grants: other.remove(&grantee).unwrap_or_default(),
                user,
                host,
            }
        })
        .collect())
}

/// Does this privilege set equal ALL PRIVILEGES at that level?
fn is_all(privs: &[String], global: bool) -> bool {
    let has = |p: &str| privs.iter().any(|x| x == p);
    let db_all = super::sqlutil::DB_PRIVILEGES.iter().filter(|p| **p != "DELETE HISTORY").all(|p| has(p));
    if global {
        db_all && ["SUPER", "SHUTDOWN", "CREATE USER", "RELOAD", "PROCESS", "FILE"].iter().all(|p| has(p))
    } else {
        db_all
    }
}

pub async fn exists(mdb: &MariaDb, user: &str, host: &str) -> Result<bool> {
    let pool = mdb.pool().await?;
    let c: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM mysql.user WHERE User = ? AND Host = ?")
        .bind(user)
        .bind(host)
        .fetch_one(&pool)
        .await?;
    Ok(c > 0)
}

fn validate_limits(l: &Limits) -> Result<()> {
    for v in [l.max_user_connections, l.max_connections_per_hour, l.max_queries_per_hour, l.max_updates_per_hour] {
        if !(0..=1_000_000_000).contains(&v) {
            bail!("Resource limits must be between 0 (unlimited) and 1,000,000,000");
        }
    }
    Ok(())
}

fn limits_clause(l: &Limits) -> String {
    format!(
        "WITH MAX_USER_CONNECTIONS {} MAX_CONNECTIONS_PER_HOUR {} MAX_QUERIES_PER_HOUR {} MAX_UPDATES_PER_HOUR {}",
        l.max_user_connections, l.max_connections_per_hour, l.max_queries_per_hour, l.max_updates_per_hour
    )
}

fn validate_grants(grants: &[Grant]) -> Result<Vec<(String, Vec<String>, bool)>> {
    let mut out = Vec::new();
    for g in grants {
        let global = g.database == "*";
        if !global {
            validate_db_name(&g.database).or_else(|e| if is_system_schema(&g.database) { Ok(()) } else { Err(e) })?;
        }
        let privs = validate_privileges(&g.privileges, global)?;
        if privs.is_empty() && !g.grant_option {
            continue;
        }
        out.push((g.database.clone(), privs, g.grant_option));
    }
    Ok(out)
}

fn grant_sql(acct: &str, db: &str, privs: &[String], grant_option: bool) -> String {
    let on = if db == "*" { "*.*".to_string() } else { format!("{}.*", ident(db)) };
    let p = if privs.is_empty() { "USAGE".to_string() } else if privs == ["ALL"] { "ALL PRIVILEGES".into() } else { privs.join(", ") };
    format!("GRANT {p} ON {on} TO {acct}{}", if grant_option { " WITH GRANT OPTION" } else { "" })
}

#[derive(Debug, Deserialize)]
pub struct CreateReq {
    pub user: String,
    pub hosts: Vec<String>,
    pub password: String,
    #[serde(default)]
    pub require_ssl: bool,
    #[serde(default)]
    pub limits: Limits,
    #[serde(default)]
    pub grants: Vec<Grant>,
}

async fn exec_all(mdb: &MariaDb, stmts: &[String]) -> Result<()> {
    let pool = mdb.pool().await?;
    let mut tx = pool.begin().await?;
    for s in stmts {
        sqlx::raw_sql(sqlx::AssertSqlSafe(s.clone())).execute(&mut *tx).await.map_err(|e| match e {
            sqlx::Error::Database(d) => anyhow::anyhow!("{}", d.message()),
            other => other.into(),
        })?;
    }
    tx.commit().await?;
    Ok(())
}

pub async fn create(mdb: &MariaDb, req: &CreateReq) -> Result<()> {
    validate_user(&req.user)?;
    if is_protected_user(&req.user) {
        bail!("'{}' is reserved", req.user);
    }
    if req.hosts.is_empty() || req.hosts.len() > 20 {
        bail!("Add between 1 and 20 hosts");
    }
    for h in &req.hosts {
        validate_host(h)?;
        if exists(mdb, &req.user, h).await? {
            bail!("User '{}'@'{h}' already exists", req.user);
        }
    }
    validate_password(&req.password)?;
    validate_limits(&req.limits)?;
    let grants = validate_grants(&req.grants)?;
    let mut stmts = Vec::new();
    for h in &req.hosts {
        let acct = account(&req.user, h);
        stmts.push(format!(
            "CREATE USER {acct} IDENTIFIED BY {}{} {}",
            super::sqlutil::literal(&req.password),
            if req.require_ssl { " REQUIRE SSL" } else { "" },
            limits_clause(&req.limits)
        ));
        for (db, privs, go) in &grants {
            stmts.push(grant_sql(&acct, db, privs, *go));
        }
    }
    // DDL auto-commits, so on failure clean up whatever got created.
    if let Err(e) = exec_all(mdb, &stmts).await {
        for h in &req.hosts {
            let _ = exec_all(mdb, &[format!("DROP USER IF EXISTS {}", account(&req.user, h))]).await;
        }
        return Err(e);
    }
    Ok(())
}

#[derive(Debug, Deserialize)]
pub struct UpdateReq {
    /// New password (omit to keep).
    pub password: Option<String>,
    pub require_ssl: Option<bool>,
    pub locked: Option<bool>,
    pub limits: Option<Limits>,
    /// Replaces all database/global grants when present.
    pub grants: Option<Vec<Grant>>,
    /// Rename the host part of the account.
    pub new_host: Option<String>,
}

pub async fn update(mdb: &MariaDb, user: &str, host: &str, req: &UpdateReq) -> Result<()> {
    if is_protected_user(user) {
        bail!("'{user}' is managed by the system and can't be changed here");
    }
    if !exists(mdb, user, host).await? {
        bail!("User '{user}'@'{host}' not found");
    }
    let mut acct = account(user, host);
    let mut stmts = Vec::new();
    if let Some(nh) = req.new_host.as_deref().filter(|h| *h != host) {
        validate_host(nh)?;
        if exists(mdb, user, nh).await? {
            bail!("User '{user}'@'{nh}' already exists");
        }
        let renamed = account(user, nh);
        stmts.push(format!("RENAME USER {acct} TO {renamed}"));
        acct = renamed;
    }
    if let Some(pw) = &req.password {
        validate_password(pw)?;
        stmts.push(format!("ALTER USER {acct} IDENTIFIED BY {}", super::sqlutil::literal(pw)));
    }
    if let Some(ssl) = req.require_ssl {
        stmts.push(format!("ALTER USER {acct} REQUIRE {}", if ssl { "SSL" } else { "NONE" }));
    }
    if let Some(l) = &req.limits {
        validate_limits(l)?;
        stmts.push(format!("ALTER USER {acct} {}", limits_clause(l)));
    }
    if let Some(lock) = req.locked {
        stmts.push(format!("ALTER USER {acct} ACCOUNT {}", if lock { "LOCK" } else { "UNLOCK" }));
    }
    if let Some(grants) = &req.grants {
        let grants = validate_grants(grants)?;
        stmts.push(format!("REVOKE ALL PRIVILEGES, GRANT OPTION FROM {acct}"));
        for (db, privs, go) in &grants {
            stmts.push(grant_sql(&acct, db, privs, *go));
        }
    }
    if stmts.is_empty() {
        return Ok(());
    }
    exec_all(mdb, &stmts).await
}

pub async fn drop(mdb: &MariaDb, user: &str, host: &str) -> Result<()> {
    if is_protected_user(user) {
        bail!("'{user}' is managed by the system and can't be deleted");
    }
    if !exists(mdb, user, host).await? {
        bail!("User '{user}'@'{host}' not found");
    }
    exec_all(mdb, &[format!("DROP USER {}", account(user, host))]).await
}

/// SHOW GRANTS output, for transparency.
pub async fn show_grants(mdb: &MariaDb, user: &str, host: &str) -> Result<Vec<String>> {
    validate_user(user).or_else(|e| if is_protected_user(user) { Ok(()) } else { Err(e) })?;
    validate_host(host)?;
    let pool = mdb.pool().await?;
    let rows = sqlx::query(sqlx::AssertSqlSafe(format!("SHOW GRANTS FOR {}", account(user, host)))).fetch_all(&pool).await?;
    Ok(rows
        .iter()
        .filter_map(|r| r.try_get::<String, _>(0).ok())
        // Never return password hashes to the browser.
        .map(|g| mask_secrets(&g))
        .collect())
}

static RE_SECRET: std::sync::LazyLock<regex::Regex> =
    std::sync::LazyLock::new(|| regex::Regex::new(r"(PASSWORD|USING)\s+'(?:[^'\\]|\\.)*'").unwrap());

/// Replace password hashes / auth strings in a GRANT line, keeping the rest.
fn mask_secrets(g: &str) -> String {
    RE_SECRET.replace_all(g, "$1 '••••••'").into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grant_statements() {
        let a = account("app", "10.0.0.%");
        assert_eq!(grant_sql(&a, "shop", &["SELECT".into(), "INSERT".into()], false), "GRANT SELECT, INSERT ON `shop`.* TO 'app'@'10.0.0.%'");
        assert_eq!(grant_sql(&a, "*", &["ALL".into()], true), "GRANT ALL PRIVILEGES ON *.* TO 'app'@'10.0.0.%' WITH GRANT OPTION");
    }

    #[test]
    fn masks_only_the_secret() {
        let g = "GRANT USAGE ON *.* TO `a`@`%` IDENTIFIED BY PASSWORD '*F4BD67' WITH MAX_USER_CONNECTIONS 20";
        assert_eq!(mask_secrets(g), "GRANT USAGE ON *.* TO `a`@`%` IDENTIFIED BY PASSWORD '••••••' WITH MAX_USER_CONNECTIONS 20");
        let v = "GRANT USAGE ON *.* TO `b`@`h` IDENTIFIED VIA ed25519 USING 'abc' OR unix_socket";
        assert_eq!(mask_secrets(v), "GRANT USAGE ON *.* TO `b`@`h` IDENTIFIED VIA ed25519 USING '••••••' OR unix_socket");
    }

    #[test]
    fn grant_validation() {
        let g = vec![Grant { database: "shop".into(), privileges: vec!["select".into()], grant_option: false }];
        assert_eq!(validate_grants(&g).unwrap()[0].1, vec!["SELECT"]);
        let bad = vec![Grant { database: "x`; DROP".into(), privileges: vec!["SELECT".into()], grant_option: false }];
        assert!(validate_grants(&bad).is_err());
    }
}
