CREATE TABLE backup_destinations (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    name        TEXT NOT NULL UNIQUE,
    endpoint    TEXT NOT NULL,
    region      TEXT NOT NULL,
    bucket      TEXT NOT NULL,
    prefix      TEXT NOT NULL DEFAULT '',
    access_key  TEXT NOT NULL,
    secret_enc  TEXT NOT NULL,          -- encrypted with master.key
    path_style  INTEGER NOT NULL DEFAULT 1,
    created_at  INTEGER NOT NULL
);

CREATE TABLE backup_schedules (
    id             INTEGER PRIMARY KEY AUTOINCREMENT,
    name           TEXT NOT NULL,
    kind           TEXT NOT NULL,       -- physical | logical | binlog
    destination_id INTEGER NOT NULL REFERENCES backup_destinations(id) ON DELETE CASCADE,
    cron           TEXT NOT NULL,       -- 5-field, server local time
    databases      TEXT,                -- JSON array for logical, NULL = all
    keep_count     INTEGER NOT NULL DEFAULT 7,
    keep_days      INTEGER NOT NULL DEFAULT 0,
    enabled        INTEGER NOT NULL DEFAULT 1,
    last_run_at    INTEGER,
    created_at     INTEGER NOT NULL
);

CREATE TABLE backups (
    id             TEXT PRIMARY KEY,
    schedule_id    INTEGER REFERENCES backup_schedules(id) ON DELETE SET NULL,
    destination_id INTEGER NOT NULL REFERENCES backup_destinations(id) ON DELETE CASCADE,
    kind           TEXT NOT NULL,
    status         TEXT NOT NULL,       -- running | success | failed | deleted
    started_at     INTEGER NOT NULL,
    finished_at    INTEGER,
    size_bytes     INTEGER NOT NULL DEFAULT 0,
    object_prefix  TEXT NOT NULL,
    manifest       TEXT,                -- plaintext manifest JSON (also stored encrypted in S3)
    error          TEXT,
    job_id         TEXT
);
CREATE INDEX idx_backups_started ON backups(started_at DESC);

CREATE TABLE binlog_uploads (
    destination_id INTEGER NOT NULL REFERENCES backup_destinations(id) ON DELETE CASCADE,
    name           TEXT NOT NULL,
    size_bytes     INTEGER NOT NULL,
    start_ts       INTEGER,
    end_ts         INTEGER NOT NULL,
    object_key     TEXT NOT NULL,
    uploaded_at    INTEGER NOT NULL,
    PRIMARY KEY (destination_id, name)
);
