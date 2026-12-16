<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/mdbconsole-dark.webp">
    <img src="assets/mdbconsole-light.webp" alt="MDBConsole" width="420">
  </picture>
</p>

<p align="center"><strong>MariaDB Management Console</strong><br>Run production databases with confidence.<br><em>Monitor. Manage. Replicate. Recover.</em></p>

# MDBConsole

MDBConsole is a management console for **MariaDB servers** (the service and command-line tool are called `mdbpanel`). Install it on a fresh VPS with one command, then manage everything from the browser: install and tune MariaDB, watch live statistics, manage databases, users and the firewall, open phpMyAdmin with one click, and back up to S3 with encryption and point-in-time restore.

It ships as a single static Rust binary with the web UI embedded. There is nothing else to install.

## Features

| Area | What you get |
|---|---|
| **MariaDB** | Pick a version and install it with live logs; start, stop, restart, status; Galera-ready base config |
| **Monitoring** | QPS, reads/writes, IOPS, connections, InnoDB health, process list, slow-query log |
| **Configuration** | Every changeable variable in a table, raw `my.cnf` editor, validation before apply, history with per-change undo |
| **Databases & users** | Create/alter/drop databases (charset, collation, engine), users with host rules and grants |
| **Firewall** | UFW or firewalld, lockout protection, risky changes auto-roll back unless confirmed |
| **phpMyAdmin** | One-click sign-in (no password typing), served behind the panel's own login |
| **Replication** | One-click GTID master/replica: pair two servers with a token, live read-only copy, pause/resume, promote |
| **Galera cluster** | Multi-master cluster: create, join with a token, status, leave, recovery |
| **Alerts** | Email, webhook (Slack/Discord/JSON) and Telegram notifications for failed or overdue backups, MariaDB down, disk, replication, Galera, certificates and sign-in abuse |
| **Backups** | Multiple S3 destinations, full physical or logical backups on your own cron schedules, incremental binlog backups, retention, verify |
| **Restore** | Scan S3 from a brand-new server, pick a point in time, restore one database or the whole server |
| **Team & roles** | Multiple people with built-in roles (Administrator, DBA, Developer, Backup operator, Read-only) or your own, enforced on every request, with optional required 2FA per role |
| **Security** | Argon2 passwords, two-factor authentication (TOTP), audit log, trusted HTTPS via Let's Encrypt |
| **Updates** | One-click self-update from GitHub Releases with checksum verification and rollback |

Supported systems: **Ubuntu 22.04 / 24.04 / 26.04** and **AlmaLinux / Rocky / RHEL 8–10**, on x86_64 or aarch64. Root access and systemd are required.

---

## Install

On a fresh server, as root:

```bash
curl -fsSL https://github.com/Flarezen-Ltd/MDBConsole/releases/latest/download/install.sh | sudo bash
```

The installer:

1. detects your OS and installs a few base packages,
2. downloads the binary and verifies its SHA-256,
3. picks a **random free port** between 20000 and 60000,
4. creates the admin user with a random password,
5. configures the firewall (your SSH port is detected and kept open),
6. starts the `mdbpanel` systemd service.

When it finishes it prints the panel URL, the administrator email and a password. The installer asks for the administrator's email address (or reads `MDBPANEL_ADMIN_EMAIL`). **Save the password; it is shown only once.**

```
  Panel URL : https://203.0.113.10:34567
  Email     : you@example.com
  Password  : ********
```

The certificate is self-signed at first, so your browser will warn you. Accept it, or get a trusted certificate later (see [HTTPS](#https-certificate)).

### Installer options

Set these as environment variables, for example `curl ... | sudo MDBPANEL_PORT=40000 bash`.

| Variable | Meaning |
|---|---|
| `MDBPANEL_PORT` | Use this port instead of a random one |
| `MDBPANEL_ADMIN_EMAIL` | Email address the first administrator signs in with (asked for if omitted) |
| `MDBPANEL_VERSION` | Install a specific release such as `v1.0.0` (default: latest) |
| `MDBPANEL_REPO` | Download from another `owner/repo` |
| `MDBPANEL_TOKEN` | GitHub token with read access, only needed for a private mirror of the releases |
| `MDBPANEL_BINARY` | Install from a local binary file instead of downloading |

Re-running the installer on a server that already has the panel keeps the existing port and data and only replaces the binary.

---

## First steps

1. Open the URL and sign in with your **email address** and the password the installer printed.
2. Go to **MariaDB Server** and install a version. A live log shows progress.
3. Go to **Settings** and turn on **two-factor authentication**.
4. Go to **Backups**, create a **recovery key**, add an S3 destination and set schedules (see below).

---

## Day-to-day management

### The panel service

```bash
systemctl status mdbpanel        # is it running?
systemctl restart mdbpanel       # restart
journalctl -u mdbpanel -f        # live logs
mdbpanel info                    # show the configuration (port, data dir)
```

### Locked out?

Run these on the server:

```bash
mdbpanel reset-password --email you@example.com     # new random password (also re-enables the account)
mdbpanel reset-password --email you@example.com --password 'Your-new-long-password'
mdbpanel disable-2fa --email you@example.com       # lost your phone and recovery codes
```

### MariaDB

**MariaDB Server** page: install or remove a version, start/stop/restart, view the service log. The panel connects through the Unix socket with its own admin account (`mdbpanel_admin`); accounts starting with `mdbpanel_` are protected and hidden from the user list.

**Configuration** page: edit variables in the table or edit the raw file. Every change is checked with `mariadbd --help --verbose` before it is applied, and the history lets you undo a single change.

### Firewall

Add and remove allow/deny rules from **Firewall**. The panel refuses changes that would lock you out of the panel or SSH. Risky changes start a 60-second countdown and are **rolled back automatically** unless you confirm, so a mistake cannot cut you off.

### phpMyAdmin

**phpMyAdmin → Install**, then **Open**. You are signed in with a temporary database account that is removed afterwards. phpMyAdmin listens only on `127.0.0.1` and is reachable only through the panel after you have logged in.

### HTTPS certificate

**Settings → HTTPS certificate**: enter a domain that points to this server and a contact email. The panel proves ownership to Let's Encrypt over port 80, opens that port in the firewall only for those few seconds, installs the certificate without a restart, and renews it automatically 30 days before it expires. Afterwards open the panel at `https://your-domain:PORT`.

"Use staging" gives untrusted test certificates, useful for trying it without hitting rate limits. "Use self-signed" switches back.

### Two-factor authentication

**Settings → Two-factor authentication**: scan the QR code with any authenticator app (Google Authenticator, 1Password, Authy…) and confirm with a code. You get 8 one-time **recovery codes**; store them outside this server.

### Replication (master/replica)

**Replication** page. On the server that holds the data (the primary) create a **pairing token**; on the second server paste it under **Connect to a primary** and type `replicate`.

- The replica receives a consistent snapshot of the primary over HTTPS (pinned to the primary's certificate), then follows it live. Replicas are **read-only**.
- The primary creates a replication-only account limited to the replica's IP and opens the database port for that IP only.
- The replica uses its own GTID domain for local administrative writes, so a user created on the replica can't break replication.
- **Pause / Resume** controls the stream. **Promote to primary** detaches a replica and makes it writable, for example when the primary is lost.
- Replication traffic itself is not encrypted by MariaDB; use a private network or VPN between the servers when you can.

### Galera cluster (multi-master)

**Galera Cluster** page. On the first server choose **Create a new cluster** (its data becomes the cluster's data, MariaDB restarts once). On that node create a token under **Add a node**, then on each further server paste it under **Join an existing cluster** and type `join`.

- The panel installs the Galera packages, opens ports 3306/4567/4568/4444 only to the other nodes, and copies the data with mariabackup.
- A joining server's own data is **replaced**. It is first moved aside (`/var/lib/mysql.pre-galera-<time>`) and put back automatically if joining fails.
- Every node accepts writes. Use **three or more nodes** for production: with two, a network split makes both sides stop writing.
- **Leave the cluster** turns a node back into a normal standalone server. **Recover after a full outage** restarts the cluster from the node that was stopped last.
- Galera needs InnoDB tables with primary keys.
- Backups: run them on one node only; a restore on a clustered node should be done by leaving the cluster first.

### Alerts and notifications

**Alerts** page. Add at least one **channel**, then choose what to watch.

- **Channels:** email (SMTP with STARTTLS, TLS or none), a webhook (generic JSON, Slack or Discord format) or Telegram. Each has a minimum severity, an on/off switch and a **Send test** button. Passwords, tokens and webhook URLs are stored encrypted and never shown again.
- **What is watched:** failed jobs (backups, restores, certificate renewals, updates), **overdue backup schedules** (catches silent failures), MariaDB down, disk filling up, connections near the limit, replication stopped or lagging, Galera node not healthy, certificate about to expire, and bursts of failed sign-ins. Thresholds are adjustable.
- A problem must last about a minute before it is reported, and you get a **Resolved** message when it clears. Ongoing problems repeat every few hours (configurable). A failing job notifies at most once per hour per kind of job.
- **Mute** notifications for 1, 8 or 24 hours during planned maintenance; alerts are still recorded in the history.
- Alerts are sent by the server itself, so they cannot report that the whole server (or the panel) is down. For that, add an external uptime check on the panel port.

### Your profile

Open the menu at the top right → **Your profile** to set your name, job title, phone and photo. Until you set a name the header shows your email; afterwards it shows your name and photo. The photo is cropped to a square and resized in your browser, stored in the panel database (PNG, JPEG or WebP, up to 300 KB), and can be removed again. Every signed-in person may edit their own profile whatever their role. Your email (used to sign in) is changed under Settings.

### Team and roles

People sign in with their **email address** and password. Accounts created before email sign-in existed sign in with their old username once, then are asked to add an email address.

**Team & roles** (Administrators, and anyone whose role has *Manage team and roles*).

- **People:** add accounts with an email address (what they sign in with), a name and a role. Leave the password empty to generate a temporary one; it is shown once, and the person must choose their own at first sign-in. You can edit, disable, delete, reset a password, reset 2FA, or sign someone out everywhere.
- **Roles:** a role is a list of permissions (view and manage for each area, plus *Open phpMyAdmin*, *Restore*, *Manage HTTPS and updates*, *Manage team and roles*). Built-in roles:

| Role | For | Can |
|---|---|---|
| Administrator | owners | everything |
| DBA | running the databases | server, config, databases, DB users, phpMyAdmin, backups, restore, replication/Galera, alerts; sees the firewall and audit log |
| Developer | application teams | create and change databases, see monitoring, config and DB users |
| Backup operator | backup duty | manage backup destinations, schedules and runs; cannot restore |
| Read-only | auditors, support | look at everything operational, change nothing |

  Create **custom roles** by ticking exactly the permissions you want. A role can **require two-factor authentication**: its members must set it up before they can use anything else.
- **Enforced on the server**, not just hidden in the menu: every API request is checked against the role, and anything not explicitly allowed is for administrators only.
- **Safety rules:** at least one active administrator always remains; you can't delete, disable or change the role of your own account; nobody can give someone a role with more access than they have themselves; disabling a person or changing a role signs them out immediately.
- *Open phpMyAdmin* signs in with full administrator rights on the database server, so only give it to people you would trust with that.
- Every change is recorded in the **Audit log**. If the last administrator is locked out, run `mdbpanel reset-password` on the server: it also re-enables the account.

### Audit log

**Audit log** lists every sign-in (including failed ones) and every change made through the panel, with user, IP and detail. You can filter by area and search.

### Updating the panel

**Settings → Panel updates → Check**, then **Update**. The panel downloads the release for your architecture, verifies the checksum, tests that the new binary runs, swaps it in, and restarts itself. The previous binary is kept as `/usr/local/bin/mdbpanel.prev`:

```bash
mdbpanel rollback && systemctl restart mdbpanel
```

Releases are public, so no token is needed. **Settings → Panel updates** lists the changelog of **every release you would install** before you click Update, an update banner appears for administrators when a newer version exists, and after an update a "What's new" notice shows what changed. The full history is in [CHANGELOG.md](CHANGELOG.md).

---

## Import & migrate

**Import & migrate** (permission `import.run`) moves an existing MySQL/MariaDB database onto this server.

- **SQL file**: upload a dump (`.sql`, `.gz`, `.zst`); it is scanned, then imported in the background. Dumps cannot run shell commands, write files, touch the `mysql` schema or create accounts.
- **Remote server**: give a host and an account with SELECT, SHOW VIEW, TRIGGER, EVENT, LOCK TABLES, PROCESS and RELOAD. The source must allow this server's IP. The password is used for the session only. The copy is one-time (stop writes on the source first). Row counts are verified.

On a Galera cluster, large imports are limited by how fast data replicates to the other nodes.

## Backups and restore

### How backups work

- Data is **compressed and encrypted on the server** before it leaves it. S3 only ever sees ciphertext.
- Encryption uses a **recovery key** (post-quantum age identity, `AGE-SECRET-KEY-PQ-1…`) that you create under **Backups**. The server keeps only the public half; the secret half is shown to you once so you can store it.
- **Keep the recovery key somewhere safe and separate from the server. If you lose it, the backups cannot be restored. Nobody, including us, can recover it.**
- Backup types:
  - **Physical** (mariabackup): fastest, restores the whole server, tied to the MariaDB major version.
  - **Logical** (SQL dumps): per-database, portable across versions.
  - **Binlog**: uploads new binary-log files regularly for point-in-time recovery. Binlogs are never purged locally before they are uploaded.
- **You choose every schedule** with a cron expression (server local time) and a retention rule. A common setup is binlog every 5 minutes, a physical backup nightly, and a logical backup weekly.
- In S3 everything lives under `<prefix>mdbpanel/v1/<server-id>/`, so several servers can share one bucket.

Set up: **Backups → Recovery key**, then **Destinations** (endpoint, bucket, access key, secret; use **Test**), then **Schedules**. **Verify** on a backup re-reads it from S3 and checks integrity without restoring.

### Restoring

**Restore** is a four-step wizard: choose the S3 destination, enter the recovery key, pick a restore point on the timeline (optionally a point in time), then type `restore` to confirm.

- **Whole server (physical)** replaces the data directory. The old one is kept beside it as `/var/lib/mysql.pre-restore-<timestamp>` so nothing is lost if you change your mind.
- **Single database (logical)** restores only the databases you select, leaving the rest untouched.
- **Point in time** replays binlogs up to the time you choose.

### Disaster recovery on a new server

1. Install the panel on the new server (same command as above).
2. **Restore → choose or add the S3 destination**; the panel lists the servers it finds there.
3. Select the server, paste the recovery key, pick a restore point and confirm.

If MariaDB is not installed, the panel installs the matching major version first. This whole flow was tested by wiping a server completely and restoring it from S3; all data and checksums matched.

---

## Files and locations

| Path | Purpose |
|---|---|
| `/usr/local/bin/mdbpanel` | The binary |
| `/etc/mdbpanel/config.toml` | Panel configuration (port, data dir) |
| `/var/lib/mdbpanel/` | Panel database, TLS certificates, master key (`master.key`) |
| `/etc/systemd/system/mdbpanel.service` | systemd unit |

`master.key` encrypts stored secrets such as S3 credentials. Do not delete it, and do not copy it to untrusted places.

### Uninstall

This removes the panel only; MariaDB and your data stay. Remove MariaDB from the panel first if you want it gone.

```bash
systemctl disable --now mdbpanel
rm -f /etc/systemd/system/mdbpanel.service /usr/local/bin/mdbpanel*
rm -rf /etc/mdbpanel /var/lib/mdbpanel
systemctl daemon-reload
```

Remember to remove the panel's port from your firewall afterwards.

---

## Troubleshooting

| Problem | What to do |
|---|---|
| Can't reach the panel | Check `systemctl status mdbpanel` and that its port is open in the firewall and at your cloud provider |
| Forgot the URL or port | `mdbpanel info` on the server |
| Browser shows a certificate warning | Expected with the self-signed certificate; use [Let's Encrypt](#https-certificate) |
| Let's Encrypt fails | The domain must point to this server and port 80 must be reachable from the internet; the error message says which |
| A job failed | **Jobs & Logs** keeps the full log of every install, backup and restore |
| Panel won't start after an update | `mdbpanel rollback && systemctl restart mdbpanel` |

---

## Development

Requirements: Rust (stable), Node.js 22 and pnpm. For static musl builds without root, `cargo-zigbuild` with zig works.

```bash
# run the API locally (dev mode: no TLS, mock system actions)
cargo run -p mdbpanel -- --config dev-data/config.toml serve

# run the web UI with hot reload (proxies /api to the backend)
cd web && pnpm install && pnpm dev

# tests and checks
cargo test -p mdbpanel
cd web && pnpm exec tsc --noEmit && pnpm lint

# production build (frontend + static binary into dist/)
scripts/build.sh x86_64

# build and deploy to a test server
TEST_HOST=root@1.2.3.4 scripts/deploy-test.sh
```

Releases are built by GitHub Actions: write the notes in `CHANGELOG.md`, bump the version in `crates/mdbpanel/Cargo.toml`, push a tag such as `v1.3.0`, and the workflow publishes the binaries, checksums, `install.sh` and the notes. The steps are in [RELEASING.md](RELEASING.md).

The architecture and roadmap are in [PLAN.md](PLAN.md).
