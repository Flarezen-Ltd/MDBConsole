-- One-time pairing secrets and short-lived snapshot tickets for node-to-node setup.
CREATE TABLE cluster_tokens (
    token_hash TEXT PRIMARY KEY,
    purpose    TEXT NOT NULL,          -- replica | galera | snapshot
    created_at INTEGER NOT NULL,
    expires_at INTEGER NOT NULL,
    used_at    INTEGER
);
