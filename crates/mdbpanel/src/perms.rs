//! Permissions and the access policy of every API route.
//!
//! A role is a list of permission ids (or "*" for everything). `policy()` maps a route to what
//! it needs. It defaults to "administrators only", so a route nobody remembered to classify can
//! never be reached by a restricted role; a test checks that every registered route is classified.

use axum::http::Method;

pub struct PermDef {
    pub id: &'static str,
    pub group: &'static str,
    pub label: &'static str,
    pub description: &'static str,
    /// Grants control over the whole server or other people's access.
    pub sensitive: bool,
}

const fn p(id: &'static str, group: &'static str, label: &'static str, description: &'static str, sensitive: bool) -> PermDef {
    PermDef { id, group, label, description, sensitive }
}

pub const CATALOGUE: &[PermDef] = &[
    p("monitoring.view", "Overview", "View dashboard and monitoring", "Live statistics, process list, slow queries, system information.", false),
    p("jobs.view", "Overview", "View jobs and logs", "Progress and output of installs, backups, restores and other background jobs.", false),
    p("audit.view", "Overview", "View the audit log", "Who signed in and what each person changed.", false),
    p("mariadb.view", "MariaDB server", "View server status", "Version, service state and the service log.", false),
    p("mariadb.manage", "MariaDB server", "Install, start, stop and restart", "Install or remove MariaDB, control the service, kill queries, change slow-log settings.", true),
    p("config.view", "Configuration", "View configuration", "Variables, config files and their history.", false),
    p("config.edit", "Configuration", "Change configuration", "Edit variables and config files, undo changes.", true),
    p("databases.view", "Databases", "View databases", "Databases, tables and sizes.", false),
    p("databases.manage", "Databases", "Create, change and drop databases", "Includes dropping tables and running table maintenance.", true),
    p("dbusers.view", "Database users", "View database users", "Accounts, hosts and their grants.", false),
    p("dbusers.manage", "Database users", "Create, change and drop database users", "Includes changing passwords and privileges.", true),
    p("phpmyadmin.use", "phpMyAdmin", "Open phpMyAdmin", "One-click sign-in with full administrator rights on the database server.", true),
    p("phpmyadmin.manage", "phpMyAdmin", "Install and manage phpMyAdmin", "Install, remove, disable and sign out all sessions.", false),
    p("firewall.view", "Firewall", "View firewall rules", "", false),
    p("firewall.manage", "Firewall", "Change firewall rules", "Opening or closing ports, including the panel's own.", true),
    p("backups.view", "Backups", "View backups", "Destinations (without secrets), schedules and history.", false),
    p("backups.manage", "Backups", "Manage backups", "Destinations, schedules, running and deleting backups, the recovery key.", true),
    p("restore.run", "Backups", "Restore from backups", "Replace live data with a backup. Needs the recovery key.", true),
    p("import.run", "Backups", "Import and migrate data", "Load SQL files and copy databases from another server. Runs arbitrary SQL against this server, so give it only to people you trust with the data.", true),
    p("cluster.view", "Replication & Galera", "View replication and cluster status", "", false),
    p("cluster.manage", "Replication & Galera", "Manage replication and clusters", "Pair servers, promote replicas, create or join Galera clusters.", true),
    p("alerts.view", "Alerts", "View alerts", "Active alerts, rules and history.", false),
    p("alerts.manage", "Alerts", "Manage alerts", "Notification channels, rules and muting.", false),
    p("system.manage", "Panel", "Manage HTTPS and updates", "Issue certificates and update the panel.", true),
    p("users.manage", "Panel", "Manage team and roles", "Create people, change their roles and reset their access.", true),
];

pub fn is_known(id: &str) -> bool {
    CATALOGUE.iter().any(|d| d.id == id)
}

pub fn has(perms: &[String], needed: &str) -> bool {
    perms.iter().any(|p| p == "*" || p == needed)
}

pub fn has_any(perms: &[String], needed: &[&str]) -> bool {
    needed.iter().any(|n| has(perms, n))
}

/// Whether `actor` may hand out a role holding `granted`: nobody can give away more than they have.
pub fn can_grant(actor: &[String], granted: &[String]) -> bool {
    if actor.iter().any(|p| p == "*") {
        return true;
    }
    !granted.iter().any(|p| p == "*") && granted.iter().all(|g| has(actor, g))
}

#[derive(Debug, PartialEq, Eq)]
pub enum Policy {
    /// No session needed (login, health, node pairing with its own token).
    Public,
    /// Any signed-in user, even one who still has to change a password or set up 2FA.
    Gate,
    /// Any signed-in user whose account is in good standing.
    Authed,
    /// Needs one of these permissions.
    Perm(&'static [&'static str]),
}

use Policy::{Authed, Gate, Perm, Public};

/// `path` is the route pattern as registered (without the `/api` prefix), e.g. `/jobs/{id}`.
pub fn policy(method: &Method, path: &str) -> Policy {
    let get = method == Method::GET;
    match path {
        "/health" | "/auth/login" | "/auth/login/2fa" | "/cluster/node/join" | "/cluster/node/snapshot" => Public,
        "/auth/me" | "/auth/logout" | "/auth/password" | "/auth/email" | "/auth/2fa" | "/auth/2fa/setup" | "/auth/2fa/enable" | "/auth/2fa/disable" | "/auth/2fa/recovery" => Gate,

        "/system/info" | "/metrics" | "/metrics/latest" | "/mariadb/processlist" | "/mariadb/global-status" | "/mariadb/innodb-status" | "/mariadb/slowlog" => Perm(&["monitoring.view"]),
        "/jobs" | "/jobs/{id}" | "/jobs/{id}/logs" | "/jobs/{id}/ws" => Perm(&["jobs.view"]),
        "/audit" => Perm(&["audit.view"]),

        "/mariadb/status" | "/mariadb/versions" | "/databases-meta/charsets" | "/auth/profile" | "/auth/avatar" | "/auth/avatar/{id}" => Authed,
        "/mariadb/logs" => Perm(&["mariadb.view"]),
        "/mariadb/install" | "/mariadb/uninstall" | "/mariadb/service" | "/mariadb/kill" | "/mariadb/slowlog/settings" | "/mariadb/slowlog/clear" => Perm(&["mariadb.manage"]),

        "/config/variables" | "/config/recommendations" | "/config/files" | "/config/file" | "/config/history" | "/config/history/{id}" if get => Perm(&["config.view"]),
        "/config/variables" | "/config/file" | "/config/history/{id}/revert" => Perm(&["config.edit"]),

        "/databases" | "/databases/{name}/tables" if get => Perm(&["databases.view"]),
        "/databases" | "/databases/{name}" | "/databases/{name}/drop" | "/databases/{name}/tables/action" => Perm(&["databases.manage"]),

        "/users" | "/users/{user}/{host}/grants" if get => Perm(&["dbusers.view"]),
        "/users" | "/users/{user}/{host}" => Perm(&["dbusers.manage"]),

        "/firewall" | "/firewall/mariadb" if get => Perm(&["firewall.view"]),
        "/firewall/rules" | "/firewall/rules/delete" | "/firewall/enabled" | "/firewall/default" | "/firewall/confirm" | "/firewall/rollback" => Perm(&["firewall.manage"]),

        "/pma" => Perm(&["phpmyadmin.use", "phpmyadmin.manage"]),
        "/pma/sso" => Perm(&["phpmyadmin.use"]),
        "/pma/install" | "/pma/remove" | "/pma/enabled" | "/pma/signout-all" => Perm(&["phpmyadmin.manage"]),

        "/backups/key" | "/backups/destinations" | "/backups/schedules" | "/backups/history" | "/backups/binlogs" if get => Perm(&["backups.view"]),
        "/backups/key/generate" | "/backups/key/import" | "/backups/destinations" | "/backups/destinations/test" | "/backups/destinations/{id}" | "/backups/schedules" | "/backups/schedules/{id}" | "/backups/schedules/{id}/run" | "/backups/run" | "/backups/history/{id}" | "/backups/history/{id}/verify" => {
            Perm(&["backups.manage"])
        }
        "/restore/scan" | "/restore/catalog" | "/restore/start" => Perm(&["restore.run"]),

        "/cluster/replication" | "/cluster/galera" => Perm(&["cluster.view"]),
        "/cluster/token" | "/cluster/replica/connect" | "/cluster/replica/stop" | "/cluster/replica/start" | "/cluster/replica/promote" | "/cluster/primary/revoke" | "/cluster/galera/bootstrap" | "/cluster/galera/join" | "/cluster/galera/leave" | "/cluster/galera/recover" => Perm(&["cluster.manage"]),

        "/alerts" | "/alerts/history" => Perm(&["alerts.view"]),
        "/alerts/settings" | "/alerts/mute" | "/alerts/channels" | "/alerts/channels/test" | "/alerts/channels/{id}" | "/alerts/channels/{id}/test" | "/alerts/channels/{id}/test-edit" => Perm(&["alerts.manage"]),

        "/tls" | "/tls/issue" | "/tls/revert" | "/update" | "/update/config" | "/update/seen" | "/update/apply" => Perm(&["system.manage"]),

        p if p.starts_with("/team/") || p == "/team" => Perm(&["users.manage"]),
        p if p.starts_with("/imports") => Perm(&["import.run"]),

        // Anything not classified above is for administrators only.
        _ => Perm(&["*"]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn perms(l: &[&str]) -> Vec<String> {
        l.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn wildcard_and_exact() {
        assert!(has(&perms(&["*"]), "anything"));
        assert!(has(&perms(&["a.b"]), "a.b"));
        assert!(!has(&perms(&["a.b"]), "a.c"));
        assert!(has_any(&perms(&["x"]), &["y", "x"]));
        assert!(!has_any(&perms(&[]), &["y"]));
    }

    #[test]
    fn nobody_grants_more_than_they_have() {
        assert!(can_grant(&perms(&["*"]), &perms(&["*"])));
        assert!(can_grant(&perms(&["a", "b"]), &perms(&["a"])));
        assert!(!can_grant(&perms(&["a"]), &perms(&["a", "b"])));
        assert!(!can_grant(&perms(&["a", "b"]), &perms(&["*"])));
    }

    #[test]
    fn methods_matter() {
        assert_eq!(policy(&Method::GET, "/databases"), Perm(&["databases.view"]));
        assert_eq!(policy(&Method::POST, "/databases"), Perm(&["databases.manage"]));
        assert_eq!(policy(&Method::GET, "/backups/key"), Perm(&["backups.view"]));
        assert_eq!(policy(&Method::POST, "/backups/key/generate"), Perm(&["backups.manage"]));
        assert_eq!(policy(&Method::POST, "/auth/login"), Public);
    }

    #[test]
    fn unknown_routes_are_admin_only() {
        assert_eq!(policy(&Method::GET, "/does/not/exist"), Perm(&["*"]));
    }

    #[test]
    fn catalogue_is_consistent() {
        let mut ids: Vec<_> = CATALOGUE.iter().map(|d| d.id).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), CATALOGUE.len());
    }

    /// Every permission named by the policy exists, and every registered route is classified.
    #[test]
    fn every_route_is_classified() {
        let src = include_str!("api/mod.rs");
        let mut checked = 0;
        for line in src.lines().filter(|l| l.trim_start().starts_with(".route(\"")) {
            let path = line.split('"').nth(1).unwrap();
            if path.starts_with("/pma") && path != "/pma" && !path.starts_with("/pma/") {
                continue;
            }
            // These two are the phpMyAdmin proxy, authenticated inside the proxy itself.
            if path == "/pma" && line.contains("any(") || path == "/pma/{*rest}" {
                continue;
            }
            let methods: Vec<Method> = [("get(", Method::GET), ("post(", Method::POST), ("delete(", Method::DELETE)].iter().filter(|(t, _)| line.contains(t)).map(|(_, m)| m.clone()).collect();
            assert!(!methods.is_empty(), "no method found on: {line}");
            for m in methods {
                let pol = policy(&m, path);
                assert_ne!(pol, Perm(&["*"]), "route {m} {path} fell through to the default");
                if let Perm(list) = pol {
                    for id in list {
                        assert!(*id == "*" || is_known(id), "{path} names unknown permission {id}");
                    }
                }
                checked += 1;
            }
        }
        assert!(checked > 100, "only {checked} routes checked");
    }
}
