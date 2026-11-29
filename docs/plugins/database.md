# Its own database

With the `storage` permission, a plugin's server part gets its own SQLite database:
`plugin-data/<id>.db`, next to Hearth's database.

## Migrations

The plugin's `migrations/` folder holds SQL files named by number: `001-init.sql`,
`002-ratings.sql`, … Each runs once, in order, when the server part starts; what ran is
recorded in the table `_hearth_migrations`. Two files with the same number, or a name that
doesn't start with its number, stop the plugin with an error.

```sql
-- migrations/001-ratings.sql
CREATE TABLE ratings (
  user_id  INTEGER NOT NULL,
  album_id INTEGER NOT NULL,
  stars    INTEGER NOT NULL,
  PRIMARY KEY (user_id, album_id)
);
```

## Queries

| SDK (Rust) | Host function | Does |
|---|---|---|
| `db::exec(sql, params)` | `hearth_db_exec(sql, params)` | one statement → `(rows changed, last insert id)` |
| `db::query(sql, params)` | `hearth_db_query(sql, params)` | → columns and rows (at most 10 000 rows; blobs come as `{"b64": …}`) |

Parameters are JSON values bound to `?1`, `?2`, …

```rust
db::exec(
    "INSERT INTO ratings (user_id, album_id, stars) VALUES (?1, ?2, ?3)
     ON CONFLICT (user_id, album_id) DO UPDATE SET stars = excluded.stars",
    &[json!(user), json!(album), json!(stars)],
)?;
```

## Reading Hearth's library

With `library.read` or `history.read`, Hearth's database is attached **read-only** as
`hearth`, so the plugin's tables can be joined with it:

```rust
let rows = db::query(
    "SELECT a.title, avg(r.stars) FROM ratings r
       JOIN hearth.albums a ON a.id = r.album_id
      GROUP BY a.id",
    &[],
)?;
```

What it can read there:

| Permission | Tables |
|---|---|
| `library.read` | `artists`, `albums`, `tracks`, `track_artists`, `tags`, `tag_links`, `tag_categories`, `playlists`, `playlist_tracks`, `favorites`, `origins`, `track_analysis` (loudness and, with sound features, `bpm`, `energy`, `danceability`, `moods`; keyed by `path`) |
| `history.read` | `plays` |

**Users, sessions, settings, keys and credentials can't be read.** Nothing of Hearth's can be
written, created or dropped, and `ATTACH`, `DETACH`, `load_extension` and pragmas on Hearth's
database are refused. On its own database a few read-only pragmas work (`table_info`,
`table_xinfo`, `index_list`, `index_info`, `foreign_keys`, `foreign_key_list`, `user_version`).

The table layout is Hearth's own and may change between versions. Prefer `hearth_get` (the API)
where it gives what you need.

## Limits

- A statement may run **2 seconds**.
- The database may grow to **256 MB**.

## When the plugin is removed

Removing a plugin in Settings → Plugins asks whether to keep its data: its stored values and
its database are deleted, or stay for when it's installed again. Switching it off always keeps
them.
