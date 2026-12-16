# Changelog

All notable changes to MDBConsole. The newest release is first. Each release's notes on GitHub and
in the in-app update screen are taken from the matching section below.

Format: `## [version] - date`, with the groups **Added**, **Changed**, **Fixed** and **Security**.
Changes that are not released yet go under **Unreleased**.

## [Unreleased]

## [1.5.5] - 2026-12-16

### Fixed
- **Installer: the one-line install failed on AlmaLinux/Ubuntu** ("URL rejected: Malformed input") because the release name was overwritten by the OS version. Fixed.

### Changed
- When the installer fails it saves a log to `/var/log/mdbpanel-install.log` (no passwords in it) and shows the GitHub issues link so you can report it with the log attached.

## [1.5.4] - 2026-12-16

### Changed
- The installer shows an MDBConsole banner, numbered steps (1/6 … 6/6) and a live spinner with elapsed time while packages install and the download runs, so a slow server no longer looks stuck. The summary now includes the docs link and the lost-access guide.
- Sign-in page: "Lost access?" links to the CLI guide at mdbconsole.com/docs/cli/#reset-password.

### Fixed
- Installer: if the first package install fails (for example a damaged dnf cache), it cleans the cache and tries once more instead of stopping.

## [1.5.3] - 2026-12-16

### Changed
- New MDBConsole logo: wordmark, app icon, favicon and README images.

## [1.5.2] - 2026-12-16

### Fixed
- Installer: if the first package install fails (for example a damaged dnf cache), it cleans the cache and tries once more instead of stopping.

### Fixed
- **Settings → Panel updates → Check for updates** failed with "Failed to deserialize query string". It works again.

### Changed
- Confirmations (install update, delete user/role/channel, reset password or 2FA, remove replica access, switch certificate) now use a styled dialog instead of the browser's pop-up.
- New MDBConsole wordmark in the panel (sign-in page and sidebar, light and dark).

## [1.5.1] - 2026-12-16

### Fixed
- Sign-in page: the password box has a placeholder, a show/hide button and a light/dark/system theme switch, and "Lost access?" now links to the guide for resetting a password or turning off two-factor authentication.

## [1.5.0] - 2026-12-16

### Added
- **Import & migrate** page. Bring an existing MySQL 5.7 / 8.x / 8.4 or MariaDB database here in two ways:
  - **SQL file**: upload a `mysqldump`, `mariadb-dump` or phpMyAdmin export (`.sql`, `.sql.gz`, `.sql.zst`, up to 100 GB). Large files are sent in resumable pieces, scanned first, then imported in the background with live progress and cancel. MySQL 8 collations and version comments are converted for MariaDB, definers are handled, and shell/file/account statements in the file are refused or ignored.
  - **Remote server**: enter the source host and a read-only account; the panel scans it (databases, sizes, engines, warnings), copies the selected databases with data, views, routines, triggers and events, can copy accounts (native-password ones keep their password) and verifies row counts afterwards. The source is only read.
- **Files already on the server**: copy a big dump into the inbox folder (`/var/lib/mdbpanel/imports/inbox`) with `scp`/`rsync` and import it from there, with no browser upload. The file is read in place and never deleted.
- New permission `import.run` (Administrator and DBA roles).
- Backup files from MariaDB 11.x (`/*M!999999\- sandbox mode */` header) are accepted.

## [1.4.1] - 2026-12-16

### Changed
- Buttons, links, menus, tabs, switches and other clickable controls now show the pointer (hand) cursor; disabled ones show "not allowed".

## [1.4.0] - 2026-12-16

### Added
- **Your profile** page: set your name, job title, phone and a **profile photo** (cropped and resized in the browser). The top-right corner shows your email until you set a name, then your name and photo; the menu shows name, email and role.
- Photos also appear in the Team list.

## [1.3.0] - 2026-12-16

### Added
- Sign in with **email and password**. New installs ask for the administrator's email (or read `MDBPANEL_ADMIN_EMAIL`); people are added by email under Team & roles.
- Accounts created before this change sign in with their username once, then are asked to add an email address.
- The in-app update screen shows the **full changelog of every release you would install**, an update banner for administrators, and a **"What's new"** notice after an update.
- `CHANGELOG.md`, a release checklist (`RELEASING.md`) and automatic release notes.

### Changed
- The update source is now the public `Flarezen-Ltd/MDBConsole` repository; no access token is needed.
- `mdbpanel reset-password`, `disable-2fa` and `init` accept `--email`.

## [1.2.0] - 2026-12-16

### Added
- **Multiple people with role-based access.** Built-in roles: Administrator, DBA, Developer, Backup operator and Read-only, or create your own from a permission list. A role can require two-factor authentication.
- **Team & roles** page: add, edit, disable and delete people, reset a password or 2FA, sign someone out everywhere.
- Every API request is checked against the caller's role on the server; anything not explicitly allowed is for administrators only.
- Administrator-set passwords must be changed at first sign-in. Changing your own password keeps your current session and signs the others out.

### Changed
- New outlined MDBConsole logo.

### Fixed
- The user menu crashed when opened.

### Security
- Nobody can give someone a role with more access than they have; the last active administrator can't be removed, disabled or demoted; phpMyAdmin has its own permission because it signs in with full database rights.

## [1.1.1] - 2026-12-15

### Changed
- Rebranded to **MDBConsole** ("MariaDB Management Console"): new logo, favicon, login page and installer text. Service, CLI and file names (`mdbpanel`) are unchanged.

## [1.1.0] - 2026-12-15

### Added
- **GTID replication**: pair two servers with a one-time token; the replica gets a consistent snapshot and follows the primary read-only. Pause, resume and promote from the UI.
- **Galera multi-master clusters**: create a cluster, join more nodes with a token, see cluster health, leave a cluster, recover after a full outage.
- **Alerts and notifications** by email (SMTP), webhook (JSON, Slack, Discord) and Telegram: failed jobs, overdue backup schedules, MariaDB down, disk, connections, replication, Galera health, certificate expiry and failed sign-in bursts, with resolved messages, reminders and muting.

### Fixed
- Galera: a joining node no longer changes the cluster's panel database password.

## [1.0.1] - 2026-12-14

### Fixed
- phpMyAdmin one-click sign-in on AlmaLinux / RHEL with SELinux enforcing.
- Temporary phpMyAdmin sign-on accounts that came back with a restored backup are removed.

## [1.0.0] - 2026-12-14

First release.

### Added
- One-line installer for Ubuntu 22.04 / 24.04 / 26.04 and AlmaLinux, Rocky and RHEL 8–10 (x86_64 and aarch64); random panel port, firewall set up automatically.
- Install and manage MariaDB with live logs, start/stop/restart and a Galera-ready base configuration.
- Dashboard and monitoring: queries, reads/writes, IOPS, connections, InnoDB, process list and slow query log.
- Configuration: every variable in a table, raw `my.cnf` editor, validation before applying, history and per-change undo.
- Databases (charset, collation, engine) and database users with host rules and grants.
- Firewall (UFW and firewalld) with lockout protection and automatic rollback of risky changes.
- phpMyAdmin with one-click sign-in behind the panel's login.
- Backups to S3: physical, logical and incremental binlog backups on your own schedules, encrypted with a post-quantum recovery key, retention and verification.
- Restore: scan S3 from a fresh server, point-in-time recovery, single-database restore and full disaster recovery.
- Security: two-factor authentication (TOTP) with recovery codes, audit log, Let's Encrypt certificates and self-update with checksum verification and rollback.

[Unreleased]: https://github.com/Flarezen-Ltd/MDBConsole/compare/v1.4.1...HEAD
[1.5.5]: https://github.com/Flarezen-Ltd/MDBConsole/compare/v1.5.4...v1.5.5
[1.5.4]: https://github.com/Flarezen-Ltd/MDBConsole/compare/v1.5.3...v1.5.4
[1.5.3]: https://github.com/Flarezen-Ltd/MDBConsole/compare/v1.5.2...v1.5.3
[1.5.2]: https://github.com/Flarezen-Ltd/MDBConsole/compare/v1.5.1...v1.5.2
[1.5.1]: https://github.com/Flarezen-Ltd/MDBConsole/compare/v1.5.0...v1.5.1
[1.5.0]: https://github.com/Flarezen-Ltd/MDBConsole/compare/v1.4.1...v1.5.0
[1.4.1]: https://github.com/Flarezen-Ltd/MDBConsole/compare/v1.4.0...v1.4.1
[1.4.0]: https://github.com/Flarezen-Ltd/MDBConsole/compare/v1.3.0...v1.4.0
[1.3.0]: https://github.com/Flarezen-Ltd/MDBConsole/compare/v1.2.0...v1.3.0
[1.2.0]: https://github.com/Flarezen-Ltd/MDBConsole/compare/v1.1.1...v1.2.0
[1.1.1]: https://github.com/Flarezen-Ltd/MDBConsole/compare/v1.1.0...v1.1.1
[1.1.0]: https://github.com/Flarezen-Ltd/MDBConsole/compare/v1.0.1...v1.1.0
[1.0.1]: https://github.com/Flarezen-Ltd/MDBConsole/compare/v1.0.0...v1.0.1
[1.0.0]: https://github.com/Flarezen-Ltd/MDBConsole/releases/tag/v1.0.0
