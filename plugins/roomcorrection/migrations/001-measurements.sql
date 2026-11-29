-- Measurements of speakers (one per position and channel), the recordings uploaded in parts
-- while they come in, and files being uploaded for import.
CREATE TABLE measurements (
    id INTEGER PRIMARY KEY,
    output TEXT NOT NULL,
    channel TEXT NOT NULL,
    position INTEGER NOT NULL DEFAULT 1,
    label TEXT NOT NULL DEFAULT '',
    created INTEGER NOT NULL DEFAULT (strftime('%s', 'now')),
    -- recording, done, failed
    state TEXT NOT NULL DEFAULT 'recording',
    -- "browser" or "input:<id>"
    mic TEXT NOT NULL,
    capture INTEGER,
    level_db REAL NOT NULL,
    sweep_seconds REAL NOT NULL,
    calibrated INTEGER NOT NULL DEFAULT 0,
    freqs TEXT,
    db TEXT,
    delay_ms REAL,
    snr_db REAL,
    peak_db REAL,
    error TEXT
);
CREATE INDEX measurements_output ON measurements (output, channel);

CREATE TABLE parts (
    measurement INTEGER NOT NULL,
    part INTEGER NOT NULL,
    data TEXT NOT NULL,
    PRIMARY KEY (measurement, part)
);

CREATE TABLE uploads (
    token TEXT NOT NULL,
    part INTEGER NOT NULL,
    data TEXT NOT NULL,
    created INTEGER NOT NULL DEFAULT (strftime('%s', 'now')),
    PRIMARY KEY (token, part)
);
