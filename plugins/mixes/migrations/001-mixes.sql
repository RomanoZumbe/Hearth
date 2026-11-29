-- Smart playlists: a saved search in Hearth's search language, with a sort and a limit.
-- owner 0 is the household (open servers, guests).
CREATE TABLE smartlists (
    id            INTEGER PRIMARY KEY,
    owner         INTEGER NOT NULL,
    name          TEXT NOT NULL,
    query         TEXT NOT NULL,
    sort          TEXT NOT NULL DEFAULT 'random',
    limit_count   INTEGER,
    limit_minutes INTEGER,
    shared        INTEGER NOT NULL DEFAULT 0,
    created       INTEGER NOT NULL,
    updated       INTEGER NOT NULL
);
CREATE INDEX smartlists_owner ON smartlists (owner);

-- The generated mixes per person (0: the household's, from everyone's listening).
CREATE TABLE mixes (
    person    INTEGER NOT NULL,
    key       TEXT NOT NULL,
    title     TEXT NOT NULL,
    subtitle  TEXT NOT NULL DEFAULT '',
    kind      TEXT NOT NULL,           -- 'mix' | 'mood'
    tracks    TEXT NOT NULL,           -- JSON [track ids]
    covers    TEXT NOT NULL,           -- JSON [album ids]
    position  INTEGER NOT NULL DEFAULT 0,
    generated INTEGER NOT NULL,        -- ms
    PRIMARY KEY (person, key)
);

-- Radios that keep a zone's queue topped up.
CREATE TABLE radios (
    zone     TEXT PRIMARY KEY,
    person   INTEGER NOT NULL,
    seed     TEXT NOT NULL,            -- JSON {kind, id, title}
    recent   TEXT NOT NULL DEFAULT '[]',
    liked    TEXT NOT NULL DEFAULT '[]',
    disliked TEXT NOT NULL DEFAULT '[]',
    started  INTEGER NOT NULL
);
