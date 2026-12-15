CREATE TABLE notify_channels (
    id           INTEGER PRIMARY KEY AUTOINCREMENT,
    name         TEXT NOT NULL,
    kind         TEXT NOT NULL,                 -- email | webhook | telegram
    config_enc   TEXT NOT NULL,                 -- encrypted JSON (holds passwords / tokens)
    min_severity TEXT NOT NULL DEFAULT 'warning',
    enabled      INTEGER NOT NULL DEFAULT 1,
    created_at   INTEGER NOT NULL
);

-- Alerts that are currently firing.
CREATE TABLE alert_state (
    key         TEXT PRIMARY KEY,
    rule        TEXT NOT NULL,
    severity    TEXT NOT NULL,
    message     TEXT NOT NULL,
    since       INTEGER NOT NULL,
    notified_at INTEGER NOT NULL
);

CREATE TABLE alert_log (
    id        INTEGER PRIMARY KEY AUTOINCREMENT,
    ts        INTEGER NOT NULL,
    rule      TEXT NOT NULL,
    key       TEXT NOT NULL,
    severity  TEXT NOT NULL,
    status    TEXT NOT NULL,                    -- firing | reminder | resolved | event | test
    message   TEXT NOT NULL,
    delivered TEXT                              -- JSON: [{"channel":"..","ok":true,"error":null}]
);
CREATE INDEX idx_alert_log_ts ON alert_log(ts DESC);
