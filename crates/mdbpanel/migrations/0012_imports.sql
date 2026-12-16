-- Importing data: resumable uploads of SQL files and a history of imports/migrations.
CREATE TABLE import_uploads (
    id         TEXT PRIMARY KEY,
    user_id    INTEGER NOT NULL,
    filename   TEXT NOT NULL,
    size       INTEGER NOT NULL,          -- announced size in bytes
    received   INTEGER NOT NULL DEFAULT 0,
    path       TEXT NOT NULL,
    status     TEXT NOT NULL,             -- uploading | ready | deleted
    scan       TEXT,                      -- JSON result of the last scan
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE TABLE imports (
    id          TEXT PRIMARY KEY,
    kind        TEXT NOT NULL,            -- file | remote
    user_id     INTEGER NOT NULL,
    title       TEXT NOT NULL,
    status      TEXT NOT NULL,            -- running | success | failed | cancelled
    options     TEXT,                     -- JSON (never holds passwords)
    result      TEXT,                     -- JSON report
    error       TEXT,
    job_id      TEXT,
    upload_id   TEXT,
    created_at  INTEGER NOT NULL,
    finished_at INTEGER
);
CREATE INDEX idx_imports_created ON imports(created_at DESC);

-- DBAs may import (administrators have everything already).
UPDATE roles SET permissions = replace(permissions, '"restore.run"', '"restore.run","import.run"') WHERE id = 2 AND builtin = 1;
