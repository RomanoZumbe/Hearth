-- One rating per person and album.
CREATE TABLE ratings (
    user_id  INTEGER NOT NULL,
    album_id INTEGER NOT NULL,
    stars    INTEGER NOT NULL CHECK (stars BETWEEN 1 AND 5),
    rated_at INTEGER NOT NULL DEFAULT (strftime('%s', 'now')),
    PRIMARY KEY (user_id, album_id)
);
CREATE INDEX ratings_album ON ratings (album_id);
