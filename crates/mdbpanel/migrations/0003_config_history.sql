-- Every change the panel makes to a MariaDB option file.
CREATE TABLE config_history (
    id             INTEGER PRIMARY KEY AUTOINCREMENT,
    ts             INTEGER NOT NULL,
    user_id        INTEGER,
    path           TEXT NOT NULL,
    content_before TEXT NOT NULL,
    content_after  TEXT NOT NULL,
    note           TEXT
);
CREATE INDEX idx_config_history_path ON config_history(path, ts DESC);
