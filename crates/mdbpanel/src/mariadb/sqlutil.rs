//! Identifier/literal quoting and input validation for DDL/DCL statements,
//! which can't use bind parameters.

use anyhow::{bail, Result};

/// Databases the panel never lets users drop or alter.
pub const SYSTEM_SCHEMAS: &[&str] = &["mysql", "information_schema", "performance_schema", "sys"];

/// Accounts the panel manages itself or that MariaDB needs.
pub const PROTECTED_USERS: &[&str] = &["root", "mysql", "mariadb.sys", super::ADMIN_USER];

pub fn is_system_schema(name: &str) -> bool {
    SYSTEM_SCHEMAS.iter().any(|s| s.eq_ignore_ascii_case(name))
}

/// Prefix for accounts the panel creates for itself (e.g. phpMyAdmin sign-on).
pub const PANEL_USER_PREFIX: &str = "mdbpanel_";

pub fn is_protected_user(user: &str) -> bool {
    PROTECTED_USERS.contains(&user) || user.starts_with(PANEL_USER_PREFIX)
}

/// `name` -> `` `name` `` (backticks doubled).
pub fn ident(name: &str) -> String {
    format!("`{}`", name.replace('`', "``"))
}

/// String literal safe for MariaDB's default sql_mode (backslash escapes enabled).
pub fn literal(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('\'');
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\'' => out.push_str("\\'"),
            '\0' => out.push_str("\\0"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\x1a' => out.push_str("\\Z"),
            c => out.push(c),
        }
    }
    out.push('\'');
    out
}

/// `'user'@'host'`
pub fn account(user: &str, host: &str) -> String {
    format!("{}@{}", literal(user), literal(host))
}

pub fn validate_db_name(name: &str) -> Result<()> {
    if name.is_empty() || name.len() > 64 {
        bail!("Database name must be 1–64 characters");
    }
    if !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$' || c == '-') {
        bail!("Use only letters, digits, _, $ and -");
    }
    if is_system_schema(name) {
        bail!("'{name}' is a reserved system database");
    }
    Ok(())
}

pub fn validate_table_name(name: &str) -> Result<()> {
    if name.is_empty() || name.len() > 64 || name.contains('\0') {
        bail!("invalid table name");
    }
    Ok(())
}

pub fn validate_user(user: &str) -> Result<()> {
    if user.is_empty() || user.len() > 80 {
        bail!("Username must be 1–80 characters");
    }
    if !user.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-')) {
        bail!("Use only letters, digits, '_', '.' and '-' in usernames");
    }
    Ok(())
}

/// Host: localhost, hostname, IPv4/IPv6, wildcard (`%`, `_`) or `ip/netmask`.
pub fn validate_host(host: &str) -> Result<()> {
    if host.is_empty() || host.len() > 255 {
        bail!("Host must be 1–255 characters");
    }
    if !host.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '%' | '_' | ':' | '-' | '/')) {
        bail!("Invalid host '{host}' — use a hostname, IP, IP/netmask or % wildcards");
    }
    Ok(())
}

pub fn validate_password(pw: &str) -> Result<()> {
    if pw.len() < 8 {
        bail!("Password must be at least 8 characters");
    }
    if pw.len() > 256 || pw.contains('\0') {
        bail!("Password is too long or contains invalid characters");
    }
    Ok(())
}

/// Privileges grantable at database level.
pub const DB_PRIVILEGES: &[&str] = &[
    "SELECT", "INSERT", "UPDATE", "DELETE", "CREATE", "DROP", "INDEX", "ALTER", "CREATE TEMPORARY TABLES", "LOCK TABLES",
    "EXECUTE", "CREATE VIEW", "SHOW VIEW", "CREATE ROUTINE", "ALTER ROUTINE", "EVENT", "TRIGGER", "REFERENCES", "DELETE HISTORY",
];

/// Additional privileges only meaningful globally (*.*).
pub const GLOBAL_ONLY_PRIVILEGES: &[&str] = &[
    "RELOAD", "SHUTDOWN", "PROCESS", "FILE", "SHOW DATABASES", "SUPER", "REPLICATION SLAVE", "REPLICATION CLIENT", "CREATE USER",
    "CREATE TABLESPACE", "BINLOG ADMIN", "BINLOG MONITOR", "BINLOG REPLAY", "CONNECTION ADMIN", "FEDERATED ADMIN", "READ_ONLY ADMIN",
    "REPLICATION MASTER ADMIN", "REPLICATION SLAVE ADMIN", "SET USER", "SLAVE MONITOR",
];

/// Normalise and whitelist a privilege list. `ALL` is accepted on its own.
pub fn validate_privileges(privs: &[String], global: bool) -> Result<Vec<String>> {
    let mut out = Vec::new();
    for p in privs {
        let up = p.trim().to_ascii_uppercase().split_whitespace().collect::<Vec<_>>().join(" ");
        let up = if up == "ALL PRIVILEGES" { "ALL".to_string() } else { up };
        let ok = up == "ALL" || DB_PRIVILEGES.contains(&up.as_str()) || (global && GLOBAL_ONLY_PRIVILEGES.contains(&up.as_str()));
        if !ok {
            bail!("Privilege '{p}' is not allowed {}", if global { "" } else { "on a database" });
        }
        if !out.contains(&up) {
            out.push(up);
        }
    }
    if out.contains(&"ALL".to_string()) {
        return Ok(vec!["ALL".into()]);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quoting() {
        assert_eq!(ident("a`b"), "`a``b`");
        assert_eq!(literal("it's"), "'it\\'s'");
        assert_eq!(literal("a\\'; DROP"), "'a\\\\\\'; DROP'");
        assert_eq!(account("app", "10.0.0.%"), "'app'@'10.0.0.%'");
    }

    #[test]
    fn validation() {
        assert!(validate_db_name("shop_prod").is_ok());
        assert!(validate_db_name("my-db$1").is_ok());
        assert!(validate_db_name("mysql").is_err());
        assert!(validate_db_name("a b").is_err());
        assert!(validate_db_name("x`; drop").is_err());
        assert!(validate_user("app.user-1").is_ok());
        assert!(validate_user("bad'user").is_err());
        assert!(validate_host("192.168.1.0/255.255.255.0").is_ok());
        assert!(validate_host("%.example.com").is_ok());
        assert!(validate_host("::1").is_ok());
        assert!(validate_host("h' OR 1").is_err());
    }

    #[test]
    fn privileges() {
        let p = validate_privileges(&["select".into(), "Insert".into(), "select".into()], false).unwrap();
        assert_eq!(p, vec!["SELECT", "INSERT"]);
        assert_eq!(validate_privileges(&["ALL PRIVILEGES".into(), "SELECT".into()], false).unwrap(), vec!["ALL"]);
        assert!(validate_privileges(&["SUPER".into()], false).is_err());
        assert!(validate_privileges(&["SUPER".into()], true).is_ok());
        assert!(validate_privileges(&["DROP DATABASE; --".into()], true).is_err());
    }
}
