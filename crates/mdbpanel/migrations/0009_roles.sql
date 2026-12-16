-- Multi-user access: roles hold a JSON list of permission ids ("*" = everything).
CREATE TABLE roles (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    name        TEXT NOT NULL UNIQUE,
    description TEXT NOT NULL DEFAULT '',
    builtin     INTEGER NOT NULL DEFAULT 0,
    require_2fa INTEGER NOT NULL DEFAULT 0,
    permissions TEXT NOT NULL,
    created_at  INTEGER NOT NULL
);

INSERT INTO roles(id, name, description, builtin, permissions, created_at) VALUES
 (1, 'Administrator', 'Full access, including team management, HTTPS and updates.', 1, '["*"]', strftime('%s','now')),
 (2, 'DBA', 'Runs the databases: server, config, databases, users, backups, restore, clusters, alerts, phpMyAdmin. Cannot manage the team, firewall rules or panel updates.', 1,
  '["monitoring.view","jobs.view","audit.view","mariadb.view","mariadb.manage","config.view","config.edit","databases.view","databases.manage","dbusers.view","dbusers.manage","phpmyadmin.use","phpmyadmin.manage","firewall.view","backups.view","backups.manage","restore.run","cluster.view","cluster.manage","alerts.view","alerts.manage"]', strftime('%s','now')),
 (3, 'Developer', 'Creates and changes databases and sees how the server behaves. No server settings, no database users, no phpMyAdmin.', 1,
  '["monitoring.view","jobs.view","mariadb.view","config.view","databases.view","databases.manage","dbusers.view"]', strftime('%s','now')),
 (4, 'Backup operator', 'Manages backup destinations and schedules and runs backups. Cannot restore.', 1,
  '["monitoring.view","jobs.view","backups.view","backups.manage","alerts.view"]', strftime('%s','now')),
 (5, 'Read-only', 'Looks at everything operational, changes nothing.', 1,
  '["monitoring.view","jobs.view","mariadb.view","config.view","databases.view","dbusers.view","firewall.view","backups.view","cluster.view","alerts.view"]', strftime('%s','now'));

ALTER TABLE users ADD COLUMN role_id INTEGER NOT NULL DEFAULT 1;
ALTER TABLE users ADD COLUMN full_name TEXT NOT NULL DEFAULT '';
ALTER TABLE users ADD COLUMN email TEXT NOT NULL DEFAULT '';
ALTER TABLE users ADD COLUMN disabled INTEGER NOT NULL DEFAULT 0;
ALTER TABLE users ADD COLUMN must_change_password INTEGER NOT NULL DEFAULT 0;
ALTER TABLE users ADD COLUMN created_by INTEGER;
