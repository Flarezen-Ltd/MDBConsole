# MariaDB Server Manager — আর্কিটেকচার ও রোডম্যাপ

> ওয়ার্কিং নাম: **mdbpanel**। একটা ফ্রেশ VPS-এ এক লাইনের কমান্ডে ইনস্টল হওয়া, শুধু ডেটাবেসের জন্য ডেডিকেটেড কন্ট্রোল প্যানেল।
> Backend: Rust · Frontend: Next.js + Tailwind · Target OS: **Ubuntu 22.04/24.04** ও **AlmaLinux 8/9/10** (x86_64 + arm64)

### গৃহীত সিদ্ধান্ত (2026-12-14)
- OS: Ubuntu + AlmaLinux (প্রধান)। প্যাকেজ: apt / dnf; ফায়ারওয়াল: UFW (Ubuntu) / firewalld (Alma); কনফিগ পাথ: `/etc/mysql/mariadb.conf.d/` / `/etc/my.cnf.d/`; Alma তে SELinux কনটেক্সট হ্যান্ডেল।
- প্যানেল পোর্ট: ইনস্টলের সময় **র‍্যান্ডম ফাঁকা হাই পোর্ট** (20000–60000) বেছে নেওয়া হবে।
- ব্যাকআপ শিডিউল: সম্পূর্ণ **ইউজার-নির্ধারিত** (কোন টাইপ, কত পরপর, কোন S3, রিটেনশন) — কোনো হার্ডকোডেড ডিফল্ট শিডিউল নেই।

---

## ১. মূল আর্কিটেকচারের সিদ্ধান্ত

### ১.১ একটাই বাইনারি
- Next.js কে **static export** (`output: "export"`) করে build হবে, তারপর `rust-embed` দিয়ে Rust বাইনারির ভিতরে ঢুকিয়ে দেবো।
- ফলাফল: সার্ভারে শুধু একটা ফাইল `/usr/local/bin/mdbpanel` + একটা systemd সার্ভিস। Node.js সার্ভারে লাগবে না, আপডেট মানে শুধু বাইনারি বদলানো।
- `musl` টার্গেটে static build → যেকোনো Linux distro তে চলবে, কোনো library dependency নেই।
- MariaDB কানেকশনের জন্য pure-Rust ড্রাইভার (`sqlx` / `mysql_async`), তাই libmysqlclient লাগবে না।

### ১.২ Backend stack (Rust)
| কাজ | Crate |
|---|---|
| HTTP / WebSocket | `axum`, `tokio`, `tower-http` |
| TLS | `rustls` (`axum-server`), Let's Encrypt এর জন্য `instant-acme` |
| প্যানেলের নিজের ডেটা | SQLite (`sqlx`) — `/var/lib/mdbpanel/panel.db` |
| MariaDB কানেকশন | `sqlx` (mysql) — **unix socket + root unix_socket auth**, তাই প্যানেলকে কোনো DB পাসওয়ার্ড সংরক্ষণ করতে হয় না |
| পাসওয়ার্ড হ্যাশ | `argon2` |
| Scheduler | `tokio-cron-scheduler` (বা নিজের ছোট cron loop) |
| S3 | `aws-sdk-s3` (custom endpoint + path-style → AWS, Cloudflare R2, Wasabi, MinIO, Backblaze B2, DO Spaces সব চলবে) |
| এনক্রিপশন | `age` (streaming, passphrase/X25519) |
| কম্প্রেশন | `zstd` (async streaming) |
| OS মেট্রিক্স | `sysinfo` + `/proc/diskstats` |
| API ডকুমেন্টেশন / TS টাইপ | `utoipa` (OpenAPI) → frontend এ TS client জেনারেট |

### ১.৩ প্রসেস মডেল
- `mdbpanel` সার্ভিস **root** হিসেবে চলবে (apt, systemd, ufw, `/etc/mysql` এ লেখা — সব কিছুর জন্য root লাগে)।
- নিরাপত্তার জন্য: কোনো shell string চালানো হবে না — সব কমান্ড `Command::new(bin).args([...])` দিয়ে, প্রতিটা ইনপুট validate করা হবে। প্রতিটা অ্যাকশন **audit log** এ যাবে।
- লং-রানিং কাজ (ইনস্টল, ব্যাকআপ, রিস্টোর) → **Job system**: SQLite এ job row + লাইভ লগ WebSocket দিয়ে স্ট্রিম, প্রোগ্রেস %। ব্রাউজার বন্ধ করলেও job চলতে থাকবে, পরে এসে লগ দেখা যাবে।

### ১.৪ Frontend stack
- **Next.js (App Router, static export) + TypeScript + Tailwind CSS v4**
- **shadcn/ui** (Radix ভিত্তিক) — সুন্দর, accessible কম্পোনেন্ট; নিজস্ব কালারফুল থিম (gradient accent, glass card), **Dark/Light mode**
- **TanStack Query** (API ক্যাশ), **Recharts/ECharts** (লাইভ গ্রাফ), **CodeMirror 6** (my.cnf এডিটর), **lucide-react** আইকন, **sonner** টোস্ট
- লেআউট: ডেস্কটপে সাইডবার, মোবাইলে bottom nav / drawer; সব টেবিল মোবাইলে card view হয়ে যাবে।

### ১.৫ ডিরেক্টরি লেআউট (সার্ভারে)
```
/usr/local/bin/mdbpanel             # বাইনারি
/etc/mdbpanel/config.toml           # পোর্ট, TLS, ইত্যাদি
/etc/mdbpanel/master.key            # সিক্রেট এনক্রিপশনের key (0600)
/var/lib/mdbpanel/panel.db          # SQLite
/var/lib/mdbpanel/tls/              # self-signed / LE সার্টিফিকেট
/var/log/mdbpanel/                  # প্যানেল ও job লগ
/etc/mysql/mariadb.conf.d/90-mdbpanel.cnf   # প্যানেল-ম্যানেজড কনফিগ
```

### ১.৬ রিপোজিটরি স্ট্রাকচার
```
maridb-server-manager/
├── Cargo.toml                 # workspace
├── crates/
│   ├── mdbpanel/              # main binary (axum server + CLI)
│   │   └── src/{api,auth,jobs,mariadb,metrics,config,firewall,users,
│   │            databases,pma,backup,restore,s3,crypto,system}/
│   └── mdbpanel-backup-format/   # ব্যাকআপ manifest/format (পরে CLI recovery tool এও লাগবে)
├── web/                       # Next.js app
├── installer/install.sh       # curl | bash ইনস্টলার
├── deploy/                    # systemd unit, nginx/pma টেমপ্লেট
└── scripts/                   # dev, build, release, test-server deploy
```

---

## ২. ইনস্টলার (`install.sh`)

```bash
curl -fsSL https://<release-url>/install.sh | sudo bash
```
ধাপ:
1. OS/arch চেক (Ubuntu/Debian, x86_64/arm64), root চেক, আগে ইনস্টল আছে কিনা চেক।
2. বেসিক প্যাকেজ: Ubuntu তে `curl ca-certificates ufw gnupg`, Alma তে `curl ca-certificates firewalld`।
3. রিলিজ থেকে বাইনারি ডাউনলোড + SHA256 ভেরিফাই।
4. `mdbpanel init` চালায় → র‍্যান্ডম admin পাসওয়ার্ড, master.key, self-signed cert, SQLite মাইগ্রেশন।
5. **Firewall বেসলাইন**: বর্তমান SSH পোর্ট auto-detect করে allow (lockout এড়াতে), প্যানেল পোর্ট allow, বাকি deny → `ufw enable`।
6. systemd সার্ভিস চালু।
7. শেষে প্রিন্ট:
   ```
   Panel URL : https://<public-ip>:<random-port>
   Username  : admin
   Password  : xxxxxxxxxxxx
   ```
- সাথে CLI: `mdbpanel reset-password`, `mdbpanel update`, `mdbpanel uninstall`, `mdbpanel status`।
- ডোমেইন দিলে প্যানেল থেকেই Let's Encrypt সার্টিফিকেট নেওয়া যাবে।

> **নোট:** ইনস্টলার MariaDB ইনস্টল করবে না — সেটা প্যানেল থেকে ইউজার ভার্সন সিলেক্ট করে করবে (তোমার রিকোয়ারমেন্ট অনুযায়ী)।

---

## ৩. ফিচার ডিজাইন

### ৩.১ Auth ও নিরাপত্তা
- Argon2id পাসওয়ার্ড, HttpOnly + Secure + SameSite=Strict সেশন কুকি, CSRF টোকেন।
- লগইন rate-limit + ব্রুট-ফোর্স লকআউট, অপশনাল প্যানেল IP allowlist।
- পরে: TOTP 2FA, মাল্টি-ইউজার/রোল।

### ৩.২ MariaDB ইনস্টলেশন (ভার্সন সিলেক্ট)
- সোর্স: **MariaDB অফিসিয়াল repo** (`dlm.mariadb.com` / mirror), distro এর পুরনো প্যাকেজ না।
- ভার্সন লিস্ট: LTS গুলো হাইলাইট (10.6, 10.11, 11.4, 11.8 …) + সাপোর্টেড stable। লিস্ট MariaDB REST API থেকে ডাইনামিকালি আনা হবে, fallback হিসেবে বিল্ট-ইন লিস্ট।
- Job ধাপ (প্রতিটা প্রোগ্রেস বারে দেখাবে): repo key ও source যোগ → `apt-get update` → `mariadb-server mariadb-client mariadb-backup galera-4` ইনস্টল → প্যানেলের বেস কনফিগ লেখা → সার্ভিস স্টার্ট → secure installation (anonymous user, test DB মুছে ফেলা, remote root বন্ধ) → হেলথ চেক।
- `apt` আউটপুট লাইন-বাই-লাইন WebSocket এ লাইভ।
- পরে: মাইনর আপগ্রেড, মেজর আপগ্রেড (আগে অটো ব্যাকআপ), আনইনস্টল।

### ৩.৩ সার্ভিস কন্ট্রোল
- Start / Stop / Restart / Reload, status (uptime, PID, version, memory), `journalctl` ও error log ভিউয়ার।

### ৩.৪ Galera-ready ডিফল্ট কনফিগ (গুরুত্বপূর্ণ সিদ্ধান্ত)
আমার পরামর্শ: **শুরুতেই Galera চালু (wsrep_on=ON) না করে, "Galera-ready" করে রাখা।**

কারণ: সিঙ্গেল নোডে wsrep চালু থাকলে অযথা overhead, রিস্টার্টে bootstrap ঝামেলা (`safe_to_bootstrap`), আর কিছু সীমাবদ্ধতা চলে আসে (শুধু InnoDB, primary key ছাড়া টেবিলে সমস্যা, LOCK TABLES/XA সীমাবদ্ধ)।

তাই ইনস্টলের সময়ই সেট করবো:
- `galera-4` প্যাকেজ ইনস্টল, নোড আইডেন্টিটি (cluster name, node name, node UUID) প্যানেল DB তে।
- `server_id`, `log_bin`, `binlog_format=ROW`, **GTID** (`gtid_strict_mode`, `log_slave_updates`), `default_storage_engine=InnoDB`, `innodb_autoinc_lock_mode=2`।
- wsrep সেকশন কনফিগে লেখা থাকবে কিন্তু `wsrep_on=OFF`।

এতে লাভ: (ক) binlog এমনিতেই লাগবে ইনক্রিমেন্টাল ব্যাকআপের জন্য, (খ) পরে **master-slave** (GTID replication) বা **multi-master Galera** — যেকোনোটা একটা নোড যোগ করেই চালু করা যাবে, ডেটা মাইগ্রেশন ছাড়া।
প্যানেল UI তে এই নোডকে "Primary node" হিসেবে দেখাবে, ইঞ্জিন বদলানোর সময় (যেমন MyISAM) Galera compatibility ওয়ার্নিং দেবে।

### ৩.৫ কনফিগারেশন / প্যারামিটার এডিটর
- সোর্স: `information_schema.SYSTEM_VARIABLES` — এখানে প্রতিটা ভ্যারিয়েবলের current value, default, type, min/max, enum লিস্ট, বর্ণনা, read-only কিনা সব আছে। এটা দিয়েই **সার্চ/ফিল্টারযোগ্য টেবিল** + টাইপ অনুযায়ী ইনপুট (toggle, number, dropdown, size যেমন `512M`)।
- ক্যাটেগরি ট্যাব: InnoDB, Connections, Query cache, Logging, Replication, Galera, Security …
- পরিবর্তন সেভ করলে:
  - dynamic হলে → `SET GLOBAL` (সাথে সাথে কার্যকর) **+** `90-mdbpanel.cnf` এ persist।
  - static হলে → ফাইলে লেখা + "Restart required" ব্যাজ।
- **Raw my.cnf এডিটর** (CodeMirror, syntax highlight): সেভের আগে ব্যাকআপ, `mariadbd --validate-config` (বা `--help --verbose` dry run) দিয়ে ভ্যালিডেট, রিস্টার্ট ফেইল করলে **অটো রোলব্যাক**।
- কনফিগ হিস্টোরি + diff + রিভার্ট।
- "Tuning wizard": RAM/CPU দেখে `innodb_buffer_pool_size`, `max_connections` ইত্যাদির সাজেশন।

### ৩.৬ ড্যাশবোর্ড ও মনিটরিং
- ব্যাকগ্রাউন্ড collector প্রতি ২–৫ সেকেন্ডে `SHOW GLOBAL STATUS` + OS মেট্রিক্স নেবে, delta হিসাব করে rate বানাবে, SQLite এ সংরক্ষণ (১ দিন raw, ৩০ দিন downsampled) এবং WebSocket এ পুশ।
- কার্ড/গ্রাফ:
  - **QPS / TPS**, Com_select / insert / update / delete rate
  - **InnoDB reads/writes**, row ops, buffer pool hit ratio, dirty pages
  - **Disk IOPS** ও throughput, CPU, RAM, ডিস্ক ব্যবহার
  - Connections (current / max / aborted), threads running
  - Network bytes in/out, slow queries count, temp tables on disk, table locks waited
- **Process list** (লাইভ) + Kill query।
- **Slow query log**: প্যানেল থেকে চালু/বন্ধ, threshold সেট; লগ পার্স করে query fingerprint অনুযায়ী গ্রুপ (count, avg/max time, rows examined)।
- Error log ভিউয়ার, InnoDB status।
- পরে: অ্যালার্ট (ইমেইল / Telegram / webhook)।

### ৩.৭ ডেটাবেস ম্যানেজমেন্ট
- লিস্ট (সাইজ, টেবিল সংখ্যা, charset, collation), Create (charset/collation dropdown — `information_schema.COLLATIONS` থেকে), Alter collation, Drop (নাম টাইপ করে কনফার্ম)।
- টেবিল লেভেল: engine, rows, size, fragmentation; **Engine convert** (InnoDB ↔ Aria/MyISAM …), Optimize/Repair/Analyze।

### ৩.৮ ডেটাবেস ইউজার ম্যানেজমেন্ট
- লিস্ট সব `user@host`, Create/Edit/Delete, পাসওয়ার্ড জেনারেটর।
- **Access host**: localhost / নির্দিষ্ট IP / subnet (`10.0.0.%`) / যেকোনো জায়গা (`%`) — সাথে ওয়ার্নিং।
- Privileges: ডেটাবেস ভিত্তিক বা global, preset (Read-only, Read-write, DBA) বা কাস্টম চেকবক্স।
- `REQUIRE SSL`, resource limits (max connections/queries per hour), account lock।
- **Firewall লিংক**: রিমোট IP থেকে ইউজার অ্যালাউ করলে প্যানেল জিজ্ঞেস করবে "এই IP র জন্য 3306 খুলবো?"।

### ৩.৯ ফায়ারওয়াল
- ব্যাকএন্ড: **UFW** (Ubuntu/Debian ডিফল্ট, সহজ)।
- ডিফল্ট নীতি: incoming deny, SSH + প্যানেল পোর্ট allow, **3306 পাবলিকলি বন্ধ** — শুধু allowlist করা IP থেকে খোলা।
- UI: রুল লিস্ট, add (port, protocol, source IP/CIDR, comment), delete, enable/disable।
- **লকআউট প্রোটেকশন**: SSH বা প্যানেল পোর্ট ব্লক হবে এমন রুল দিলে ব্লক/ওয়ার্নিং; ঝুঁকিপূর্ণ পরিবর্তনের পর ৬০ সেকেন্ডের মধ্যে কনফার্ম না করলে অটো রোলব্যাক।
- পরে: fail2ban ইন্টিগ্রেশন।

### ৩.১০ phpMyAdmin + One-click login
- প্যানেল থেকে Enable করলে job: `nginx` (শুধু `127.0.0.1` এ) + `php-fpm` + phpMyAdmin (অফিসিয়াল রিলিজ, SHA ভেরিফাই) ইনস্টল।
- বাইরে থেকে সরাসরি অ্যাক্সেস নেই — প্যানেল `/pma/` পাথে **reverse proxy** করবে, তাই প্যানেলের লগইন ছাড়া phpMyAdmin পৌঁছানো যাবে না (ডাবল প্রোটেকশন)।
- **One-click login সম্ভব** — phpMyAdmin এর `auth_type = 'signon'` ব্যবহার করে:
  1. ড্যাশবোর্ডে "Open phpMyAdmin" ক্লিক → প্যানেল একটা এক-বারের, ৩০ সেকেন্ড মেয়াদি টোকেন বানায় এবং একটা স্বল্পমেয়াদি MariaDB ইউজার/পাসওয়ার্ড (বা নির্দিষ্ট ইউজার সিলেক্ট করলে সেটা) তৈরি করে।
  2. `/pma/signon.php?token=…` এ রিডাইরেক্ট → PHP স্ক্রিপ্ট localhost API তে টোকেন exchange করে credentials নেয়, PMA সেশনে বসিয়ে দেয় → phpMyAdmin সরাসরি লগইন।
  3. লগআউট/মেয়াদ শেষে টেম্প ইউজার মুছে যাবে।
- চাইলে সাধারণ username/password লগইনও (cookie auth) অপশন থাকবে।

---

## ৪. ব্যাকআপ ও রিস্টোর (সবচেয়ে গুরুত্বপূর্ণ অংশ)

### ৪.১ S3 ডেস্টিনেশন
- একাধিক S3 যোগ করা যাবে: name, endpoint, region, bucket, prefix, access key, secret key, path-style toggle।
- "Test connection" বাটন (put/get/delete একটা ছোট অবজেক্ট)।
- Access/secret key প্যানেল DB তে **master.key দিয়ে এনক্রিপ্টেড** অবস্থায় থাকবে।

### ৪.২ ব্যাকআপ টাইপ

| টাইপ | টুল | কখন | কেন |
|---|---|---|---|
| **Full – Physical snapshot** | `mariadb-backup --backup --stream=mbstream` | শিডিউল (যেমন প্রতিদিন রাত ৩টা) | বড় DB তে দ্রুততম, লক-ফ্রি, ইনক্রিমেন্টাল চেইনের বেস |
| **Full – Logical SQL** | `mariadb-dump --single-transaction --routines --triggers --events` (প্রতি DB আলাদা ফাইল) | শিডিউল / ম্যানুয়াল | ভিন্ন MariaDB ভার্সনে রিস্টোর করা যায়, একটা নির্দিষ্ট DB রিস্টোর করা যায় |
| **Incremental – Binlog** | binlog shipping | প্রতি N মিনিট (যেমন ৫/১৫ মিনিট) | **Point-in-time recovery** — যেকোনো মুহূর্তে ফিরে যাওয়া যায় |

**ইনক্রিমেন্টাল এর জন্য binlog কেন বেস্ট:** প্রতি N মিনিটে `FLUSH BINARY LOGS` → সদ্য বন্ধ হওয়া binlog ফাইলগুলো আপলোড। খুব হালকা (শুধু পরিবর্তন), লোড প্রায় শূন্য, এবং সেকেন্ড লেভেলে PITR দেয়। প্রতিটা full ব্যাকআপ তার GTID/binlog পজিশন রেকর্ড করে, তাই চেইন হয়: `Full → binlog → binlog → …`।
(`mariadb-backup --incremental` ও অপশন হিসেবে রাখা যায়, কিন্তু এটা ভারী এবং PITR দেয় না — তাই ডিফল্ট binlog।)

### ৪.৩ পাইপলাইন (ডিস্কে অস্থায়ী কপি ছাড়াই স্ট্রিমিং)
```
mariadb-backup / mariadb-dump / binlog file
      → zstd compress → age encrypt → S3 multipart upload (streaming)
```
- বড় DB হলেও লোকাল ডিস্কে জায়গা লাগবে না।
- প্রতিটা অবজেক্টের SHA-256 manifest এ থাকবে → রিস্টোরের আগে integrity চেক।
- ওভারল্যাপ ঠেকাতে job lock; I/O throttle অপশন (`ionice`/`nice`)।

### ৪.৪ এনক্রিপশন key
- প্রথমবার ব্যাকআপ সেটআপের সময় প্যানেল একটা শক্তিশালী **Backup Recovery Key** জেনারেট করবে (অথবা ইউজার নিজের দেবে), একবার দেখাবে + ডাউনলোড করার অপশন — "এই key হারালে ব্যাকআপ চিরতরে অপাঠযোগ্য" সতর্কবার্তাসহ।
- সার্ভারে key টা master.key দিয়ে এনক্রিপ্টেড থাকবে, যাতে শিডিউলড ব্যাকআপ ইউজার ছাড়াই চলে।
- ফরম্যাট: **age** (আধুনিক, অডিটেড, streaming)। প্রতিটা ব্যাকআপ সেটের manifest এ key fingerprint থাকে, তাই রিস্টোরের সময় ভুল key দিলে সাথে সাথে বলবে "Wrong key"।
- বোনাস: স্ট্যান্ডার্ড `age` ফরম্যাট হওয়ায় একদম ইমার্জেন্সিতে প্যানেল ছাড়াও ম্যানুয়ালি ডিক্রিপ্ট করা সম্ভব।

### ৪.৫ S3 লেআউট (শুধু আমাদের সিস্টেমের ব্যাকআপ চেনার জন্য)
```
<bucket>/<prefix>/mdbpanel/v1/
  servers/<server-uuid>/
    server.json.age                 # hostname, MariaDB version, কনফিগ
    full/<timestamp>-<id>/
      manifest.json.age             # টাইপ, ভার্সন, GTID, ফাইল লিস্ট, sha256, key fingerprint
      data.mbstream.zst.age   (বা db_<name>.sql.zst.age …)
    binlog/<yyyy>/<mm>/<dd>/mysql-bin.000123.zst.age
    binlog/index.json.age           # কোন binlog কোন সময়/GTID রেঞ্জ কভার করে
```
- রিস্টোর পেজ শুধু `mdbpanel/v1/` ফরম্যাটের manifest খুঁজবে → থার্ড-পার্টি ব্যাকআপ লিস্টেই আসবে না।
- **Retention policy**: যেমন শেষ ৭টা daily full, ৪টা weekly, binlog ১৪ দিন — পুরনো চেইন অটো ডিলিট (চেইন ভাঙবে এমন ফাইল মুছবে না)।

### ৪.৬ রিস্টোর ফ্লো (নতুন সার্ভারে)
1. নতুন সার্ভারে প্যানেল ইনস্টল → লগইন।
2. S3 যোগ → Restore পেজ → bucket স্ক্যান → সার্ভার লিস্ট (hostname, শেষ ব্যাকআপ টাইম) দেখাবে।
3. Recovery key দেওয়া → manifest ডিক্রিপ্ট করে **টাইমলাইন** দেখাবে: full ব্যাকআপগুলো + binlog কভারেজ।
4. বেছে নেওয়া: (ক) নির্দিষ্ট full ব্যাকআপ, অথবা (খ) **নির্দিষ্ট তারিখ-সময় (PITR)**, অথবা (গ) logical হলে নির্দিষ্ট ডেটাবেস।
5. MariaDB ইনস্টল না থাকলে manifest দেখে **একই ভার্সন অটো-ইনস্টল** (physical ব্যাকআপের জন্য একই মেজর ভার্সন বাধ্যতামূলক)।
6. বর্তমান ডেটা থাকলে আগে "pre-restore safety snapshot"।
7. Physical: stream download → decrypt → decompress → `mbstream -x` → `mariadb-backup --prepare` → stop → `--copy-back` → chown → start।
   Logical: `mariadb` client দিয়ে import।
8. PITR হলে: প্রয়োজনীয় binlog নামিয়ে `mariadb-binlog --start-position/--stop-datetime … | mariadb` দিয়ে replay।
9. হেলথ চেক + রিপোর্ট। পুরো প্রক্রিয়া লাইভ লগ ও প্রোগ্রেসসহ।

> ব্যাকআপের সাথে কনফিগ (`90-mdbpanel.cnf`) এবং `mysql` সিস্টেম DB (ইউজার/গ্রান্ট) ও যায়, তাই রিস্টোরের পর ইউজাররাও আগের মতো থাকবে।

### ৪.৭ ব্যাকআপ UI
- Destinations, Schedules (cron UI: প্রতি ঘণ্টা/দিন/সপ্তাহ + কাস্টম), Backup history (status, size, duration, লগ), "Backup now", Retention, Recovery key ম্যানেজমেন্ট।
- নিয়মিত **"Verify backup"** অপশন (ডাউনলোড + checksum + decrypt টেস্ট)।

---

## ৫. ডেভেলপমেন্ট ওয়ার্কফ্লো (WSL Ubuntu)

- টুলচেইন আছে: Rust 1.99, Node 24, pnpm — শুধু `rustup target add x86_64-unknown-linux-musl` আর `musl-tools` লাগবে।
- Dev mode: `cargo watch -x run` (API :8443) + `pnpm dev` (Next.js :3000, `/api` প্রক্সি)।
- WSL এ systemd/apt সংক্রান্ত অংশ সরাসরি টেস্ট করা ঝুঁকিপূর্ণ, তাই একটা `--dry-run`/mock মোড থাকবে; আসল ইন্টিগ্রেশন টেস্ট হবে **টেস্ট সার্ভারে**।
- `scripts/deploy-test.sh`: frontend build → release binary build → `scp` → সার্ভারে রিস্টার্ট।
- রিস্টোর টেস্টের জন্য আদর্শ হলো **দুইটা সার্ভার** (একটায় ব্যাকআপ, আরেকটায় রিস্টোর) — অথবা একটাতেই প্যানেল পুরো রিইনস্টল করে টেস্ট।

---

## ৬. রোডম্যাপ (ফেজ অনুযায়ী)

| ফেজ | কাজ | আউটপুট |
|---|---|---|
| **0. Foundation** | Cargo workspace, axum skeleton, SQLite মাইগ্রেশন, auth/session, job system + WebSocket লগ, Next.js শেল (লেআউট, থিম, লগইন পেজ), embed, installer, systemd, deploy স্ক্রিপ্ট | টেস্ট সার্ভারে ইনস্টল হয়ে লগইন করা যায় |
| **1. MariaDB Install** | ভার্সন লিস্ট, ইনস্টল job (লাইভ লগ/প্রোগ্রেস), Galera-ready বেস কনফিগ, secure setup, start/stop/restart/status | প্যানেল থেকে MariaDB ইনস্টল ও কন্ট্রোল |
| **2. Dashboard** | মেট্রিক্স collector, লাইভ চার্ট, process list, slow log | পূর্ণ ড্যাশবোর্ড |
| **3. Config** | ভ্যারিয়েবল টেবিল এডিটর, raw my.cnf এডিটর, validate + rollback, হিস্টোরি | |
| **4. Databases & Users** | DB CRUD/collation/engine, ইউজার/হোস্ট/গ্রান্ট | |
| **5. Firewall** | UFW ম্যানেজমেন্ট + লকআউট প্রোটেকশন | |
| **6. phpMyAdmin** | ইনস্টল, reverse proxy, signon one-click login | |
| **7. Backup** | S3 destinations, recovery key, full physical/logical, binlog incremental, scheduler, retention | |
| **8. Restore** | S3 স্ক্যান, টাইমলাইন, full/PITR/single-DB রিস্টোর, অটো ভার্সন ম্যাচ, DR ড্রিল টেস্ট | ফ্রেশ সার্ভারে সম্পূর্ণ রিকভারি প্রমাণিত |
| **9. Hardening & Release** | Let's Encrypt, 2FA, audit log UI, self-update, GitHub Releases CI | v1.0 |
| **ভবিষ্যৎ** | Master-slave (GTID), Galera multi-master, নোড-টু-নোড mTLS API, অ্যালার্ট | ক্লাস্টার |

---

## ৭. ঝুঁকি ও সিদ্ধান্তের নোট
- **Physical ব্যাকআপ ভার্সন-বাঁধা**: ভিন্ন মেজর ভার্সনে রিস্টোর করতে হলে logical ব্যাকআপ লাগবে — তাই ডিফল্ট শিডিউলে দুইটাই রাখার পরামর্শ (physical daily + logical weekly)।
- **Binlog ডিস্ক**: লোকাল binlog রিটেনশন (`binlog_expire_logs_seconds`) সেট করা থাকবে, কিন্তু আপলোড না হওয়া binlog কখনো purge হবে না।
- **Root ডেমন**: ইনপুট ভ্যালিডেশন + audit log + প্যানেল পোর্ট শুধু HTTPS — এগুলো বাধ্যতামূলক।
- **Recovery key হারানো = ব্যাকআপ হারানো** — UI তে বারবার মনে করিয়ে দেওয়া হবে।
