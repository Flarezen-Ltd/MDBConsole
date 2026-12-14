-- One row per collector tick (every ~5s). `data` is a JSON object of rates/gauges.
CREATE TABLE metrics (
    ts   INTEGER PRIMARY KEY,
    data TEXT NOT NULL
);
