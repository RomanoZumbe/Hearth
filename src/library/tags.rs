//! Tags in categories, attached to albums, tracks and playlists.
//!
//! * Categories group tags ("Genre", "Mood", ...). "Genre" and "Other" are built in; tags
//!   without a category of their own live in "Other". Names are unique within a category.
//! * User links are stored by natural key (track path, album artist+title, playlist id), like
//!   favourites, so rescans that renumber ids keep them.
//! * Genres become tags in the Genre category automatically: from the files (`track_genres`,
//!   filled by the scanner) or, for albums whose files have none, from MusicBrainz
//!   (`album_genres`, filled by `crate::genres`). An album has its tracks' genres. Genre names map
//!   to tags through `tag_aliases`: renaming, merging or moving a genre tag records the old name
//!   as an alias, deleting one records a suppressing alias (tag_id NULL), so later scans and
//!   lookups respect what was changed by hand.
//! * Removing a genre tag from a single item records an exclusion for that item.

use std::collections::HashMap;

use anyhow::{anyhow, bail, Result};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use super::collections::Playlist;
use super::{art_key, now_secs, row_album, row_track, Album, Library, Track, ALBUM_SELECT, TRACK_SELECT};

pub const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS tag_categories (
    id         INTEGER PRIMARY KEY,
    name       TEXT NOT NULL UNIQUE COLLATE NOCASE,
    kind       TEXT UNIQUE,                  -- 'genre' | 'other' for the built-in ones
    color      TEXT,
    position   INTEGER NOT NULL DEFAULT 100,
    created_at INTEGER NOT NULL
);
INSERT OR IGNORE INTO tag_categories(name, kind, position, created_at) VALUES ('Genre', 'genre', 0, 0);
INSERT OR IGNORE INTO tag_categories(name, kind, position, created_at) VALUES ('Other', 'other', 1000, 0);
CREATE TABLE IF NOT EXISTS tags (
    id          INTEGER PRIMARY KEY,
    name        TEXT NOT NULL COLLATE NOCASE,
    category_id INTEGER NOT NULL REFERENCES tag_categories(id),
    color       TEXT,
    genre       INTEGER NOT NULL DEFAULT 0,   -- created automatically from a genre
    created_at  INTEGER NOT NULL,
    UNIQUE (category_id, name)
);
CREATE TABLE IF NOT EXISTS tag_links (
    tag_id INTEGER NOT NULL REFERENCES tags(id) ON DELETE CASCADE,
    kind   TEXT NOT NULL,                    -- 'album' | 'track' | 'playlist'
    key    TEXT NOT NULL,
    PRIMARY KEY (tag_id, kind, key)
);
CREATE INDEX IF NOT EXISTS tag_links_item ON tag_links(kind, key);
CREATE TABLE IF NOT EXISTS tag_exclusions (
    tag_id INTEGER NOT NULL REFERENCES tags(id) ON DELETE CASCADE,
    kind   TEXT NOT NULL,
    key    TEXT NOT NULL,
    PRIMARY KEY (tag_id, kind, key)
);
CREATE TABLE IF NOT EXISTS tag_aliases (
    name   TEXT PRIMARY KEY COLLATE NOCASE,
    tag_id INTEGER REFERENCES tags(id) ON DELETE SET NULL   -- NULL: genre ignored
);
CREATE TABLE IF NOT EXISTS track_genres (
    track_id INTEGER NOT NULL REFERENCES tracks(id) ON DELETE CASCADE,
    name     TEXT NOT NULL COLLATE NOCASE,
    PRIMARY KEY (track_id, name)
);
CREATE INDEX IF NOT EXISTS track_genres_name ON track_genres(name);
-- Genres looked up online for albums whose files have none (by album key, survives rescans).
CREATE TABLE IF NOT EXISTS album_genres (
    album_key TEXT NOT NULL,
    name      TEXT NOT NULL COLLATE NOCASE,
    position  INTEGER NOT NULL,
    PRIMARY KEY (album_key, name)
);
"#;

/// Views are recreated on every start so they always match this code.
const VIEWS: &str = r#"
DROP VIEW IF EXISTS album_tags_eff;
DROP VIEW IF EXISTS track_tags_eff;
DROP VIEW IF EXISTS track_genre_tags;
DROP VIEW IF EXISTS track_genre_names;
DROP VIEW IF EXISTS album_keys;

CREATE VIEW album_keys AS
SELECT al.id AS album_id, lower(trim(ar.name)) || char(31) || lower(trim(al.title)) AS key
  FROM albums al JOIN artists ar ON ar.id = al.artist_id;

-- Genre names per track: from its file, else the album's online genres.
CREATE VIEW track_genre_names AS
SELECT track_id, name FROM track_genres
UNION
SELECT t.id, g.name FROM tracks t JOIN album_keys k ON k.album_id = t.album_id JOIN album_genres g ON g.album_key = k.key
 WHERE NOT EXISTS (SELECT 1 FROM track_genres x WHERE x.track_id = t.id);

-- Genre tag of each track's genres (through aliases, else by name in the Genre category).
CREATE VIEW track_genre_tags AS
SELECT n.track_id AS track_id, COALESCE(a.tag_id, t.id) AS tag_id
  FROM track_genre_names n
  LEFT JOIN tag_aliases a ON a.name = n.name
  LEFT JOIN tags t ON a.name IS NULL AND t.name = n.name
       AND t.category_id = (SELECT id FROM tag_categories WHERE kind = 'genre')
 WHERE COALESCE(a.tag_id, t.id) IS NOT NULL;

-- Tags in effect per track / album; auto = 1 when only a genre puts it there.
CREATE VIEW track_tags_eff AS
SELECT track_id, tag_id, MIN(auto) AS auto FROM (
    SELECT t.id AS track_id, l.tag_id AS tag_id, 0 AS auto
      FROM tag_links l JOIN tracks t ON l.kind = 'track' AND l.key = t.path
    UNION ALL
    SELECT g.track_id, g.tag_id, 1 FROM track_genre_tags g JOIN tracks t ON t.id = g.track_id
     WHERE NOT EXISTS (SELECT 1 FROM tag_exclusions x WHERE x.tag_id = g.tag_id AND x.kind = 'track' AND x.key = t.path)
) GROUP BY track_id, tag_id;

CREATE VIEW album_tags_eff AS
SELECT album_id, tag_id, MIN(auto) AS auto FROM (
    SELECT k.album_id AS album_id, l.tag_id AS tag_id, 0 AS auto
      FROM tag_links l JOIN album_keys k ON l.kind = 'album' AND l.key = k.key
    UNION ALL
    SELECT DISTINCT tr.album_id, g.tag_id, 1
      FROM track_genre_tags g JOIN tracks tr ON tr.id = g.track_id JOIN album_keys k ON k.album_id = tr.album_id
     WHERE NOT EXISTS (SELECT 1 FROM tag_exclusions x WHERE x.tag_id = g.tag_id AND x.kind = 'album' AND x.key = k.key)
) GROUP BY album_id, tag_id;
"#;

#[derive(Debug, Clone, Serialize)]
pub struct Category {
    pub id: i64,
    pub name: String,
    /// "genre" / "other" for the built-in categories (can't be deleted).
    pub kind: Option<String>,
    pub color: Option<String>,
    pub position: i64,
    pub tags: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Tag {
    pub id: i64,
    pub name: String,
    pub category_id: i64,
    pub color: Option<String>,
    /// Created automatically from a genre (and still filled from genres).
    pub genre: bool,
    pub albums: i64,
    pub tracks: i64,
    pub playlists: i64,
    /// An icon from the web app's icon set (its id).
    pub icon: Option<String>,
    /// Text with simple formatting (paragraphs, **bold**, *italic*, links), shown on the tag page.
    pub description: Option<String>,
    /// Named web links.
    pub links: Vec<TagLink>,
    /// When its picture was last set (ms), `None`: no picture. Also its cache version.
    pub image_at: Option<i64>,
}

/// A named web link of a tag (http/https only).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TagLink {
    pub name: String,
    pub url: String,
}

/// The longest description, the most links, the largest picture (bytes).
pub const MAX_DESCRIPTION: usize = 10_000;
pub const MAX_LINKS: usize = 10;
pub const MAX_IMAGE: usize = 4 << 20;

/// A picture's type from its first bytes: JPEG, PNG or WebP (nothing else is accepted).
pub fn image_type(data: &[u8]) -> Option<&'static str> {
    match data {
        [0xFF, 0xD8, 0xFF, ..] => Some("image/jpeg"),
        [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, ..] => Some("image/png"),
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => Some("image/webp"),
        _ => None,
    }
}

fn check_icon(icon: &str) -> Result<()> {
    if icon.is_empty() || icon.len() > 40 || !icon.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-') {
        bail!("icon: an icon id like \"z-music\"");
    }
    Ok(())
}

fn check_links(links: &[TagLink]) -> Result<()> {
    if links.len() > MAX_LINKS {
        bail!("at most {MAX_LINKS} links");
    }
    for l in links {
        if l.name.trim().is_empty() || l.name.chars().count() > 80 {
            bail!("a link needs a name of 1 to 80 characters");
        }
        let u = l.url.trim();
        if u.len() > 500 || !(u.starts_with("https://") || u.starts_with("http://")) || u.contains(char::is_whitespace) {
            bail!("links: http or https addresses only ({})", l.name.trim());
        }
    }
    Ok(())
}

/// A tag on one item.
#[derive(Debug, Clone, Serialize)]
pub struct ItemTag {
    pub id: i64,
    pub name: String,
    pub category_id: i64,
    pub color: Option<String>,
    /// Only there because of a genre (removing it records an exclusion).
    pub auto: bool,
    /// The tag's icon (chips show it instead of the colour dot).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct TagItems {
    pub tag: Tag,
    pub albums: Vec<Album>,
    pub tracks: Vec<Track>,
    pub playlists: Vec<Playlist>,
}

#[derive(Debug, Serialize)]
pub struct ItemTags {
    pub tags: Vec<ItemTag>,
    /// For albums and playlists: tags of each track (by track id).
    pub tracks: HashMap<i64, Vec<ItemTag>>,
}

/// A tag given by id, or by name (and category; created if new).
#[derive(Debug, Deserialize)]
pub struct TagRef {
    pub id: Option<i64>,
    pub name: Option<String>,
    pub category_id: Option<i64>,
}

/// An album whose genres should be looked up online.
#[derive(Debug, Clone)]
pub struct GenreTask {
    pub key: String,
    pub artist: String,
    pub title: String,
}

/// Genre names in a genre tag: "Rock; Pop", "Rock/Pop", multi-value tags (NUL). Commas are kept
/// ("Folk, World, & Country" is one genre on Discogs). Pure ID3v1 numbers are dropped.
pub fn split_genres(s: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for part in s.split([';', '/', '\0', '|']) {
        let g = part.trim().trim_matches(|c| c == '(' || c == ')').trim();
        if g.is_empty() || g.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        let g: String = g.split_whitespace().collect::<Vec<_>>().join(" ");
        if !out.iter().any(|o| o.eq_ignore_ascii_case(&g)) {
            out.push(g);
        }
    }
    out
}

/// Display form of a MusicBrainz genre ("alternative rock" → "Alternative Rock", "r&b" → "R&B").
pub fn genre_title(name: &str) -> String {
    const UPPER: [&str; 8] = ["r&b", "edm", "idm", "uk", "ebm", "dnb", "j-pop", "k-pop"];
    name.split(' ')
        .map(|w| {
            let lw = w.to_lowercase();
            if UPPER.contains(&lw.as_str()) {
                if lw.ends_with("-pop") {
                    format!("{}-Pop", lw[..1].to_uppercase())
                } else {
                    lw.to_uppercase()
                }
            } else {
                // Capitalize after spaces and hyphens: "hip-hop" → "Hip-Hop", "lo-fi" → "Lo-Fi".
                lw.split('-')
                    .map(|p| {
                        let mut c = p.chars();
                        c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
                    })
                    .collect::<Vec<_>>()
                    .join("-")
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Store a track's genres (scanner).
pub fn set_track_genres(c: &Connection, track_id: i64, genre: Option<&str>) -> rusqlite::Result<()> {
    c.execute("DELETE FROM track_genres WHERE track_id = ?1", [track_id])?;
    for g in genre.map(split_genres).unwrap_or_default() {
        c.execute("INSERT OR IGNORE INTO track_genres(track_id, name) VALUES (?1, ?2)", params![track_id, g])?;
    }
    Ok(())
}

fn genre_category(c: &Connection) -> rusqlite::Result<i64> {
    c.query_row("SELECT id FROM tag_categories WHERE kind = 'genre'", [], |r| r.get(0))
}

fn other_category(c: &Connection) -> rusqlite::Result<i64> {
    c.query_row("SELECT id FROM tag_categories WHERE kind = 'other'", [], |r| r.get(0))
}

/// After a scan or lookup: create tags for new genres and drop genre tags nothing uses any more.
pub fn sync_genre_tags(c: &Connection) -> rusqlite::Result<()> {
    c.execute("DELETE FROM track_genres WHERE track_id NOT IN (SELECT id FROM tracks)", [])?;
    let cat = genre_category(c)?;
    c.execute(
        "INSERT OR IGNORE INTO tags(name, category_id, genre, created_at)
         SELECT MIN(n.name), ?1, 1, ?2 FROM track_genre_names n
          WHERE NOT EXISTS (SELECT 1 FROM tag_aliases a WHERE a.name = n.name)
          GROUP BY n.name COLLATE NOCASE",
        params![cat, now_secs()],
    )?;
    c.execute(
        "DELETE FROM tags WHERE genre = 1 AND color IS NULL
           AND id NOT IN (SELECT tag_id FROM tag_links)
           AND id NOT IN (SELECT tag_id FROM track_genre_tags)
           AND id NOT IN (SELECT tag_id FROM tag_aliases WHERE tag_id IS NOT NULL)",
        [],
    )?;
    Ok(())
}

/// Views (every start) and migrations: v3 fills `track_genres` from the genre column, v4 adds
/// categories to tags (table rebuilt, since the uniqueness rule changes).
pub fn migrate(c: &Connection, version: i64) -> rusqlite::Result<()> {
    // tag extras: icon, description, links, picture (columns added where missing)
    for col in ["icon TEXT", "description TEXT", "links TEXT", "image_at INTEGER"] {
        let _ = c.execute(&format!("ALTER TABLE tags ADD COLUMN {col}"), []);
    }
    c.execute_batch(
        "CREATE TABLE IF NOT EXISTS tag_images (
             tag_id INTEGER PRIMARY KEY REFERENCES tags(id) ON DELETE CASCADE,
             mime TEXT NOT NULL, data BLOB NOT NULL);",
    )?;
    migrate_v4(c, version)
}

fn migrate_v4(c: &Connection, version: i64) -> rusqlite::Result<()> {
    if version < 4 {
        let has_category = c.prepare("SELECT category_id FROM tags LIMIT 0").is_ok();
        if !has_category {
            c.execute_batch(&format!(
                "{}
                 PRAGMA foreign_keys = OFF;
                 BEGIN;
                 CREATE TABLE tags_v4 (
                     id INTEGER PRIMARY KEY, name TEXT NOT NULL COLLATE NOCASE,
                     category_id INTEGER NOT NULL REFERENCES tag_categories(id), color TEXT,
                     genre INTEGER NOT NULL DEFAULT 0, created_at INTEGER NOT NULL, UNIQUE (category_id, name));
                 INSERT INTO tags_v4(id, name, category_id, color, genre, created_at)
                   SELECT id, name, (SELECT id FROM tag_categories WHERE kind = CASE WHEN genre = 1 THEN 'genre' ELSE 'other' END),
                          color, genre, created_at FROM tags;
                 DROP TABLE tags;
                 ALTER TABLE tags_v4 RENAME TO tags;
                 COMMIT;
                 PRAGMA foreign_keys = ON;",
                VIEWS.lines().filter(|l| l.starts_with("DROP VIEW")).collect::<Vec<_>>().join("\n")
            ))?;
        }
    }
    c.execute_batch(VIEWS)?;
    if version < 3 {
        let rows: Vec<(i64, Option<String>)> = {
            let mut st = c.prepare("SELECT id, genre FROM tracks")?;
            let r = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
            r.collect::<rusqlite::Result<_>>()?
        };
        let tx = c.unchecked_transaction()?;
        for (id, g) in rows {
            set_track_genres(&tx, id, g.as_deref())?;
        }
        tx.commit()?;
    }
    sync_genre_tags(c)
}

fn valid_color(c: &str) -> bool {
    c.len() == 7 && c.starts_with('#') && c[1..].chars().all(|x| x.is_ascii_hexdigit())
}

fn check_color(c: Option<&str>) -> Result<()> {
    match c {
        Some(col) if !valid_color(col) => bail!("colour must look like #a1b2c3, not {col:?}"),
        _ => Ok(()),
    }
}

fn clean_name(name: &str) -> Result<String> {
    let n: String = name.split_whitespace().collect::<Vec<_>>().join(" ");
    if n.is_empty() {
        bail!("a name is needed");
    }
    if n.chars().count() > 60 {
        bail!("names are limited to 60 characters");
    }
    Ok(n)
}

fn item_tag(r: &rusqlite::Row<'_>) -> rusqlite::Result<ItemTag> {
    Ok(ItemTag { id: r.get(0)?, name: r.get(1)?, category_id: r.get(2)?, color: r.get(3)?, auto: r.get::<_, i64>(4)? != 0, icon: r.get(5)? })
}

struct TagRow {
    name: String,
    category_id: i64,
}

impl Library {
    fn item_key(&self, c: &Connection, kind: &str, id: i64) -> Result<String> {
        let key: Option<String> = match kind {
            "track" => c.query_row("SELECT path FROM tracks WHERE id = ?1", [id], |r| r.get(0)).optional()?,
            "album" => c
                .query_row(
                    "SELECT ar.name, al.title FROM albums al JOIN artists ar ON ar.id = al.artist_id WHERE al.id = ?1",
                    [id],
                    |r| Ok(art_key(&[&r.get::<_, String>(0)?, &r.get::<_, String>(1)?])),
                )
                .optional()?,
            "playlist" => c.query_row("SELECT id FROM playlists WHERE id = ?1", [id], |r| Ok(r.get::<_, i64>(0)?.to_string())).optional()?,
            _ => bail!("tags go on albums, tracks and playlists"),
        };
        key.ok_or_else(|| anyhow!("no such {kind}"))
    }

    fn tag_row(c: &Connection, id: i64) -> Result<Option<TagRow>> {
        Ok(c.query_row("SELECT name, category_id FROM tags WHERE id = ?1", [id], |r| Ok(TagRow { name: r.get(0)?, category_id: r.get(1)? }))
            .optional()?)
    }

    fn category_exists(c: &Connection, id: i64) -> Result<()> {
        c.query_row("SELECT 1 FROM tag_categories WHERE id = ?1", [id], |_| Ok(())).optional()?.ok_or_else(|| anyhow!("no such category"))
    }

    fn name_taken(c: &Connection, category: i64, name: &str, except: i64) -> Result<bool> {
        Ok(c.query_row("SELECT 1 FROM tags WHERE category_id = ?1 AND name = ?2 AND id != ?3", params![category, name, except], |_| Ok(()))
            .optional()?
            .is_some())
    }

    // ----- categories -----

    pub fn tag_categories(&self) -> Result<Vec<Category>> {
        let c = self.conn.lock();
        let mut st = c.prepare(
            "SELECT k.id, k.name, k.kind, k.color, k.position, (SELECT COUNT(*) FROM tags t WHERE t.category_id = k.id)
               FROM tag_categories k ORDER BY k.position, k.name COLLATE NOCASE",
        )?;
        let r = st.query_map([], |r| Ok(Category { id: r.get(0)?, name: r.get(1)?, kind: r.get(2)?, color: r.get(3)?, position: r.get(4)?, tags: r.get(5)? }))?;
        Ok(r.collect::<rusqlite::Result<_>>()?)
    }

    pub fn create_category(&self, name: &str, color: Option<&str>) -> Result<i64> {
        let name = clean_name(name)?;
        check_color(color)?;
        let c = self.conn.lock();
        if c.query_row("SELECT 1 FROM tag_categories WHERE name = ?1", [&name], |_| Ok(())).optional()?.is_some() {
            bail!("a category called “{name}” already exists");
        }
        // New categories go after the user's others, before "Other".
        let pos: i64 = c.query_row("SELECT COALESCE(MAX(position), 0) + 10 FROM tag_categories WHERE kind IS NULL OR kind = 'genre'", [], |r| r.get(0))?;
        c.execute("INSERT INTO tag_categories(name, color, position, created_at) VALUES (?1, ?2, ?3, ?4)", params![name, color, pos.min(990), now_secs()])?;
        Ok(c.last_insert_rowid())
    }

    pub fn update_category(&self, id: i64, name: Option<&str>, color: Option<Option<&str>>, position: Option<i64>) -> Result<()> {
        let c = self.conn.lock();
        Self::category_exists(&c, id)?;
        if let Some(name) = name {
            let name = clean_name(name)?;
            if c.query_row("SELECT 1 FROM tag_categories WHERE name = ?1 AND id != ?2", params![name, id], |_| Ok(())).optional()?.is_some() {
                bail!("a category called “{name}” already exists");
            }
            c.execute("UPDATE tag_categories SET name = ?1 WHERE id = ?2", params![name, id])?;
        }
        if let Some(col) = color {
            check_color(col)?;
            c.execute("UPDATE tag_categories SET color = ?1 WHERE id = ?2", params![col, id])?;
        }
        if let Some(p) = position {
            c.execute("UPDATE tag_categories SET position = ?1 WHERE id = ?2 AND kind IS NULL", params![p.clamp(1, 990), id])?;
        }
        Ok(())
    }

    /// Delete a category; its tags move to "Other" (merged with same-named tags there).
    pub fn delete_category(&self, id: i64) -> Result<()> {
        let tags: Vec<(i64, String)> = {
            let c = self.conn.lock();
            let kind: Option<String> = c
                .query_row("SELECT kind FROM tag_categories WHERE id = ?1", [id], |r| r.get(0))
                .optional()?
                .ok_or_else(|| anyhow!("no such category"))?;
            if kind.is_some() {
                bail!("the built-in categories can't be deleted (they can be renamed)");
            }
            let mut st = c.prepare("SELECT id, name FROM tags WHERE category_id = ?1")?;
            let r = st.query_map([id], |r| Ok((r.get(0)?, r.get(1)?)))?;
            r.collect::<rusqlite::Result<_>>()?
        };
        let other = other_category(&self.conn.lock())?;
        for (tag, name) in tags {
            let existing: Option<i64> =
                self.conn.lock().query_row("SELECT id FROM tags WHERE category_id = ?1 AND name = ?2", params![other, name], |r| r.get(0)).optional()?;
            match existing {
                Some(into) => self.merge_tags(tag, into)?,
                None => self.update_tag(tag, None, None, Some(other))?,
            }
        }
        self.conn.lock().execute("DELETE FROM tag_categories WHERE id = ?1", [id])?;
        Ok(())
    }

    // ----- tags -----

    /// All tags with how many albums, tracks and playlists carry them.
    pub fn tags(&self) -> Result<Vec<Tag>> {
        let c = self.conn.lock();
        let count = |sql: &str| -> Result<HashMap<i64, i64>> {
            let mut st = c.prepare(sql)?;
            let r = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
            Ok(r.collect::<rusqlite::Result<_>>()?)
        };
        let albums = count("SELECT tag_id, COUNT(*) FROM album_tags_eff GROUP BY tag_id")?;
        let tracks = count("SELECT tag_id, COUNT(*) FROM track_tags_eff GROUP BY tag_id")?;
        let playlists = count("SELECT tag_id, COUNT(*) FROM tag_links WHERE kind = 'playlist' GROUP BY tag_id")?;
        let mut st = c.prepare("SELECT id, name, category_id, color, genre, icon, description, links, image_at FROM tags ORDER BY name COLLATE NOCASE")?;
        let rows = st.query_map([], |r| {
            Ok(Tag {
                id: r.get(0)?,
                name: r.get(1)?,
                category_id: r.get(2)?,
                color: r.get(3)?,
                genre: r.get::<_, i64>(4)? != 0,
                albums: 0,
                tracks: 0,
                playlists: 0,
                icon: r.get(5)?,
                description: r.get(6)?,
                links: r.get::<_, Option<String>>(7)?.and_then(|j| serde_json::from_str(&j).ok()).unwrap_or_default(),
                image_at: r.get(8)?,
            })
        })?;
        Ok(rows
            .filter_map(|r| r.ok())
            .map(|mut t| {
                t.albums = albums.get(&t.id).copied().unwrap_or(0);
                t.tracks = tracks.get(&t.id).copied().unwrap_or(0);
                t.playlists = playlists.get(&t.id).copied().unwrap_or(0);
                t
            })
            .collect())
    }

    pub fn tag(&self, id: i64) -> Result<Option<Tag>> {
        Ok(self.tags()?.into_iter().find(|t| t.id == id))
    }

    /// Create a tag (in "Other" when no category is given).
    pub fn create_tag(&self, name: &str, category: Option<i64>, color: Option<&str>) -> Result<i64> {
        let name = clean_name(name)?;
        check_color(color)?;
        let c = self.conn.lock();
        let category = match category {
            Some(k) => {
                Self::category_exists(&c, k)?;
                k
            }
            None => other_category(&c)?,
        };
        if Self::name_taken(&c, category, &name, 0)? {
            bail!("a tag called “{name}” already exists in that category");
        }
        c.execute("INSERT INTO tags(name, category_id, color, genre, created_at) VALUES (?1, ?2, ?3, 0, ?4)", params![name, category, color, now_secs()])?;
        let id = c.last_insert_rowid();
        // A genre that was switched off by deleting its tag now feeds this tag.
        c.execute("UPDATE tag_aliases SET tag_id = ?2 WHERE name = ?1 AND tag_id IS NULL", params![name, id])?;
        Ok(id)
    }

    /// Rename, recolour (Some(None) clears) or move a tag to another category.
    pub fn update_tag(&self, id: i64, name: Option<&str>, color: Option<Option<&str>>, category: Option<i64>) -> Result<()> {
        let c = self.conn.lock();
        let old = Self::tag_row(&c, id)?.ok_or_else(|| anyhow!("no such tag"))?;
        if let Some(col) = color {
            check_color(col)?;
        }
        let new_name = name.map(clean_name).transpose()?.unwrap_or_else(|| old.name.clone());
        let new_cat = category.unwrap_or(old.category_id);
        if new_cat != old.category_id {
            Self::category_exists(&c, new_cat)?;
        }
        if (new_name != old.name || new_cat != old.category_id) && Self::name_taken(&c, new_cat, &new_name, id)? {
            bail!("a tag called “{new_name}” already exists there; merge the two instead");
        }
        let tx = c.unchecked_transaction()?;
        if let Some(col) = color {
            tx.execute("UPDATE tags SET color = ?1 WHERE id = ?2", params![col, id])?;
        }
        let genre_cat = genre_category(&tx)?;
        // Files and lookups still say the old genre name: keep it pointing here.
        let renamed = !new_name.eq_ignore_ascii_case(&old.name);
        let left_genres = old.category_id == genre_cat && new_cat != genre_cat;
        if renamed || left_genres {
            tx.execute("INSERT OR REPLACE INTO tag_aliases(name, tag_id) VALUES (?1, ?2)", params![old.name, id])?;
        }
        if renamed && new_cat == genre_cat {
            tx.execute("DELETE FROM tag_aliases WHERE name = ?1", [&new_name])?;
        }
        tx.execute("UPDATE tags SET name = ?1, category_id = ?2 WHERE id = ?3", params![new_name, new_cat, id])?;
        tx.commit()?;
        Ok(())
    }

    /// A tag's icon, description and links (`Some(None)` / an empty list clears).
    pub fn update_tag_extras(&self, id: i64, icon: Option<Option<&str>>, description: Option<Option<&str>>, links: Option<&[TagLink]>) -> Result<()> {
        if let Some(Some(i)) = icon {
            check_icon(i)?;
        }
        if let Some(Some(d)) = description {
            if d.chars().count() > MAX_DESCRIPTION {
                bail!("the description is at most {MAX_DESCRIPTION} characters");
            }
        }
        if let Some(l) = links {
            check_links(l)?;
        }
        let c = self.conn.lock();
        Self::tag_row(&c, id)?.ok_or_else(|| anyhow!("no such tag"))?;
        if let Some(i) = icon {
            c.execute("UPDATE tags SET icon = ?1 WHERE id = ?2", params![i, id])?;
        }
        if let Some(d) = description {
            let d = d.map(str::trim).filter(|d| !d.is_empty());
            c.execute("UPDATE tags SET description = ?1 WHERE id = ?2", params![d, id])?;
        }
        if let Some(l) = links {
            let l: Vec<TagLink> = l.iter().map(|x| TagLink { name: x.name.trim().to_string(), url: x.url.trim().to_string() }).collect();
            let j = (!l.is_empty()).then(|| serde_json::to_string(&l).unwrap_or_default());
            c.execute("UPDATE tags SET links = ?1 WHERE id = ?2", params![j, id])?;
        }
        Ok(())
    }

    /// Set a tag's picture (JPEG, PNG or WebP, at most 4 MB). Returns its type.
    pub fn set_tag_image(&self, id: i64, data: &[u8]) -> Result<&'static str> {
        if data.len() > MAX_IMAGE {
            bail!("the picture is larger than {} MB", MAX_IMAGE >> 20);
        }
        let mime = image_type(data).ok_or_else(|| anyhow!("a JPEG, PNG or WebP picture, please"))?;
        let c = self.conn.lock();
        Self::tag_row(&c, id)?.ok_or_else(|| anyhow!("no such tag"))?;
        let tx = c.unchecked_transaction()?;
        tx.execute("INSERT OR REPLACE INTO tag_images(tag_id, mime, data) VALUES (?1, ?2, ?3)", params![id, mime, data])?;
        tx.execute("UPDATE tags SET image_at = ?1 WHERE id = ?2", params![chrono::Utc::now().timestamp_millis(), id])?;
        tx.commit()?;
        Ok(mime)
    }

    pub fn delete_tag_image(&self, id: i64) -> Result<bool> {
        let c = self.conn.lock();
        let n = c.execute("DELETE FROM tag_images WHERE tag_id = ?1", [id])?;
        c.execute("UPDATE tags SET image_at = NULL WHERE id = ?1", [id])?;
        Ok(n > 0)
    }

    /// A tag's picture: (bytes, type, version).
    pub fn tag_image(&self, id: i64) -> Result<Option<(Vec<u8>, String, i64)>> {
        let c = self.conn.lock();
        Ok(c.query_row(
            "SELECT i.data, i.mime, COALESCE(t.image_at, 0) FROM tag_images i JOIN tags t ON t.id = i.tag_id WHERE i.tag_id = ?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?)
    }

    /// Delete a tag everywhere. Genres it came from stay switched off.
    pub fn delete_tag(&self, id: i64) -> Result<()> {
        let c = self.conn.lock();
        let t = Self::tag_row(&c, id)?.ok_or_else(|| anyhow!("no such tag"))?;
        let tx = c.unchecked_transaction()?;
        let from_genres = tx.query_row("SELECT 1 FROM track_genre_names WHERE name = ?1 LIMIT 1", [&t.name], |_| Ok(())).optional()?.is_some();
        if from_genres {
            tx.execute("INSERT OR REPLACE INTO tag_aliases(name, tag_id) VALUES (?1, NULL)", [&t.name])?;
        }
        tx.execute("UPDATE tag_aliases SET tag_id = NULL WHERE tag_id = ?1", [id])?;
        tx.execute("DELETE FROM tag_images WHERE tag_id = ?1", [id])?;
        tx.execute("DELETE FROM tags WHERE id = ?1", [id])?;
        tx.commit()?;
        Ok(())
    }

    /// Merge `from` into `into`: items, genres and aliases of `from` move over.
    pub fn merge_tags(&self, from: i64, into: i64) -> Result<()> {
        if from == into {
            bail!("pick a different tag to merge into");
        }
        let c = self.conn.lock();
        let t = Self::tag_row(&c, from)?.ok_or_else(|| anyhow!("no such tag"))?;
        Self::tag_row(&c, into)?.ok_or_else(|| anyhow!("no such tag to merge into"))?;
        let tx = c.unchecked_transaction()?;
        tx.execute("INSERT OR IGNORE INTO tag_links(tag_id, kind, key) SELECT ?2, kind, key FROM tag_links WHERE tag_id = ?1", params![from, into])?;
        tx.execute(
            "INSERT OR IGNORE INTO tag_exclusions(tag_id, kind, key) SELECT ?2, kind, key FROM tag_exclusions x WHERE tag_id = ?1
               AND NOT EXISTS (SELECT 1 FROM tag_links l WHERE l.tag_id = ?2 AND l.kind = x.kind AND l.key = x.key)",
            params![from, into],
        )?;
        tx.execute("UPDATE tag_aliases SET tag_id = ?2 WHERE tag_id = ?1", params![from, into])?;
        tx.execute("INSERT OR REPLACE INTO tag_aliases(name, tag_id) VALUES (?1, ?2)", params![t.name, into])?;
        // the extras: the target keeps its own, and takes the other's where it has none
        tx.execute(
            "UPDATE tags SET icon = COALESCE(icon, (SELECT icon FROM tags WHERE id = ?1)),
                             description = COALESCE(description, (SELECT description FROM tags WHERE id = ?1)),
                             links = COALESCE(links, (SELECT links FROM tags WHERE id = ?1)) WHERE id = ?2",
            params![from, into],
        )?;
        if tx.execute("INSERT OR IGNORE INTO tag_images(tag_id, mime, data) SELECT ?2, mime, data FROM tag_images WHERE tag_id = ?1", params![from, into])? > 0 {
            tx.execute("UPDATE tags SET image_at = (SELECT image_at FROM tags WHERE id = ?1) WHERE id = ?2", params![from, into])?;
        }
        tx.execute("DELETE FROM tag_images WHERE tag_id = ?1", [from])?;
        tx.execute("DELETE FROM tags WHERE id = ?1", [from])?;
        tx.commit()?;
        Ok(())
    }

    /// Put a tag on an item (creating the tag when given by a new name). Returns the tag id.
    pub fn tag_item(&self, kind: &str, id: i64, tag: &TagRef) -> Result<i64> {
        let tag_id = match (tag.id, tag.name.as_deref()) {
            (Some(t), _) => t,
            (None, Some(name)) => {
                let name = clean_name(name)?;
                let existing: Option<i64> = {
                    let c = self.conn.lock();
                    let cat = match tag.category_id {
                        Some(k) => k,
                        None => other_category(&c)?,
                    };
                    c.query_row("SELECT id FROM tags WHERE category_id = ?1 AND name = ?2", params![cat, name], |r| r.get(0)).optional()?
                };
                match existing {
                    Some(t) => t,
                    None => self.create_tag(&name, tag.category_id, None)?,
                }
            }
            _ => bail!("give a tag id or name"),
        };
        let c = self.conn.lock();
        Self::tag_row(&c, tag_id)?.ok_or_else(|| anyhow!("no such tag"))?;
        let key = self.item_key(&c, kind, id)?;
        c.execute("DELETE FROM tag_exclusions WHERE tag_id = ?1 AND kind = ?2 AND key = ?3", params![tag_id, kind, key])?;
        c.execute("INSERT OR IGNORE INTO tag_links(tag_id, kind, key) VALUES (?1, ?2, ?3)", params![tag_id, kind, key])?;
        Ok(tag_id)
    }

    /// Take a tag off an item; a genre tag is excluded for that item.
    pub fn untag_item(&self, kind: &str, id: i64, tag_id: i64) -> Result<()> {
        let c = self.conn.lock();
        let key = self.item_key(&c, kind, id)?;
        c.execute("DELETE FROM tag_links WHERE tag_id = ?1 AND kind = ?2 AND key = ?3", params![tag_id, kind, key])?;
        let still = match kind {
            "track" => c.query_row("SELECT 1 FROM track_tags_eff WHERE track_id = ?1 AND tag_id = ?2", params![id, tag_id], |_| Ok(())).optional()?,
            "album" => c.query_row("SELECT 1 FROM album_tags_eff WHERE album_id = ?1 AND tag_id = ?2", params![id, tag_id], |_| Ok(())).optional()?,
            _ => None,
        };
        if still.is_some() {
            c.execute("INSERT OR IGNORE INTO tag_exclusions(tag_id, kind, key) VALUES (?1, ?2, ?3)", params![tag_id, kind, key])?;
        }
        Ok(())
    }

    fn tags_of_tracks(c: &Connection, where_sql: &str, arg: i64) -> Result<HashMap<i64, Vec<ItemTag>>> {
        let sql = format!(
            "SELECT e.track_id, g.id, g.name, g.category_id, g.color, e.auto, g.icon FROM track_tags_eff e JOIN tags g ON g.id = e.tag_id
              WHERE e.track_id IN ({where_sql}) ORDER BY g.name COLLATE NOCASE"
        );
        let mut st = c.prepare(&sql)?;
        let rows = st.query_map([arg], |r| {
            Ok((r.get::<_, i64>(0)?, ItemTag { id: r.get(1)?, name: r.get(2)?, category_id: r.get(3)?, color: r.get(4)?, auto: r.get::<_, i64>(5)? != 0, icon: r.get(6)? }))
        })?;
        let mut map: HashMap<i64, Vec<ItemTag>> = HashMap::new();
        for r in rows {
            let (t, tag) = r?;
            map.entry(t).or_default().push(tag);
        }
        Ok(map)
    }

    /// Tags of an item; for albums and playlists also those of their tracks.
    pub fn item_tags(&self, kind: &str, id: i64) -> Result<ItemTags> {
        let c = self.conn.lock();
        self.item_key(&c, kind, id)?;
        let sql = match kind {
            "track" => "SELECT g.id, g.name, g.category_id, g.color, e.auto, g.icon FROM track_tags_eff e JOIN tags g ON g.id = e.tag_id WHERE e.track_id = ?1 ORDER BY g.name COLLATE NOCASE",
            "album" => "SELECT g.id, g.name, g.category_id, g.color, e.auto, g.icon FROM album_tags_eff e JOIN tags g ON g.id = e.tag_id WHERE e.album_id = ?1 ORDER BY g.name COLLATE NOCASE",
            _ => "SELECT g.id, g.name, g.category_id, g.color, 0, g.icon FROM tag_links l JOIN tags g ON g.id = l.tag_id WHERE l.kind = 'playlist' AND l.key = CAST(?1 AS TEXT) ORDER BY g.name COLLATE NOCASE",
        };
        let tags = {
            let mut st = c.prepare(sql)?;
            let r = st.query_map([id], item_tag)?;
            r.collect::<rusqlite::Result<Vec<_>>>()?
        };
        let tracks = match kind {
            "album" => Self::tags_of_tracks(&c, "SELECT id FROM tracks WHERE album_id = ?1", id)?,
            "playlist" => Self::tags_of_tracks(
                &c,
                "SELECT t.id FROM playlist_tracks pt JOIN tracks t ON t.id = pt.track_id OR (pt.track_id IS NULL AND t.path = pt.path) WHERE pt.playlist_id = ?1",
                id,
            )?,
            _ => HashMap::new(),
        };
        Ok(ItemTags { tags, tracks })
    }

    /// Everything carrying a tag.
    pub fn tag_items(&self, id: i64) -> Result<Option<TagItems>> {
        let Some(tag) = self.tag(id)? else { return Ok(None) };
        let playlist_ids: Vec<i64> = {
            let c = self.conn.lock();
            let mut st = c.prepare("SELECT CAST(key AS INTEGER) FROM tag_links WHERE tag_id = ?1 AND kind = 'playlist'")?;
            let r = st.query_map([id], |r| r.get(0))?;
            r.collect::<rusqlite::Result<_>>()?
        };
        let playlists = self.playlists()?.into_iter().filter(|p| playlist_ids.contains(&p.id)).collect();
        let c = self.conn.lock();
        let albums = {
            let sql = format!(
                "{ALBUM_SELECT} WHERE al.id IN (SELECT album_id FROM album_tags_eff WHERE tag_id = ?1)
                 GROUP BY al.id ORDER BY ar.name COLLATE NOCASE, al.year, al.title COLLATE NOCASE"
            );
            let mut st = c.prepare(&sql)?;
            let r = st.query_map([id], row_album)?;
            r.collect::<rusqlite::Result<Vec<_>>>()?
        };
        let tracks = {
            let sql = format!(
                "{TRACK_SELECT} WHERE t.id IN (SELECT track_id FROM track_tags_eff WHERE tag_id = ?1)
                 ORDER BY ar.name COLLATE NOCASE, al.title COLLATE NOCASE, t.disc_no, t.track_no LIMIT 2000"
            );
            let mut st = c.prepare(&sql)?;
            let r = st.query_map([id], row_track)?;
            r.collect::<rusqlite::Result<Vec<_>>>()?
        };
        Ok(Some(TagItems { tag, albums, tracks, playlists }))
    }

    /// Track ids carrying a tag (for playing a tag), in library order.
    pub fn tag_track_ids(&self, id: i64) -> Result<Vec<i64>> {
        let c = self.conn.lock();
        let mut st = c.prepare(
            "SELECT t.id FROM tracks t JOIN albums al ON al.id = t.album_id JOIN artists ar ON ar.id = al.artist_id
              WHERE t.id IN (SELECT track_id FROM track_tags_eff WHERE tag_id = ?1)
              ORDER BY ar.name COLLATE NOCASE, al.year, al.title COLLATE NOCASE, t.disc_no, t.track_no",
        )?;
        let r = st.query_map([id], |r| r.get(0))?;
        Ok(r.collect::<rusqlite::Result<_>>()?)
    }

    /// Remove links of a deleted playlist.
    pub(crate) fn forget_playlist_tags(c: &Connection, id: i64) -> rusqlite::Result<()> {
        c.execute("DELETE FROM tag_links WHERE kind = 'playlist' AND key = ?1", [id.to_string()])?;
        Ok(())
    }

    // ----- online genres -----

    /// Albums whose files have no genre and whose online lookup is due.
    pub fn albums_needing_genres(&self, limit: usize) -> Result<Vec<GenreTask>> {
        let c = self.conn.lock();
        let rows: Vec<(String, String)> = {
            let mut st = c.prepare(
                "SELECT ar.name, al.title FROM albums al JOIN artists ar ON ar.id = al.artist_id
                  WHERE NOT EXISTS (SELECT 1 FROM tracks t JOIN track_genres g ON g.track_id = t.id WHERE t.album_id = al.id)
                  ORDER BY al.id",
            )?;
            let r = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
            r.collect::<rusqlite::Result<_>>()?
        };
        let mut out = Vec::new();
        for (artist, title) in rows {
            let key = art_key(&[&artist, &title]);
            if self.lookup_due(&c, "genres", &key)? {
                out.push(GenreTask { key, artist, title });
                if out.len() >= limit {
                    break;
                }
            }
        }
        Ok(out)
    }

    /// Store an album's online genres (best first) and update the genre tags.
    pub fn store_album_genres(&self, key: &str, status: &str, genres: &[String]) -> Result<()> {
        let c = self.conn.lock();
        let tx = c.unchecked_transaction()?;
        tx.execute("DELETE FROM album_genres WHERE album_key = ?1", [key])?;
        for (i, g) in genres.iter().enumerate() {
            tx.execute("INSERT OR IGNORE INTO album_genres(album_key, name, position) VALUES (?1, ?2, ?3)", params![key, g, i as i64])?;
        }
        tx.execute(
            "INSERT INTO remote_art(kind, key, status, fetched_at) VALUES ('genres', ?1, ?2, ?3)
             ON CONFLICT(kind, key) DO UPDATE SET status = excluded.status, fetched_at = excluded.fetched_at",
            params![key, status, now_secs()],
        )?;
        sync_genre_tags(&tx)?;
        tx.commit()?;
        Ok(())
    }

    /// (albums with online genres, albums still to look up) for the status page.
    pub fn online_genre_stats(&self) -> Result<(i64, i64)> {
        let c = self.conn.lock();
        Ok(c.query_row(
            "SELECT (SELECT COUNT(DISTINCT album_key) FROM album_genres),
                    (SELECT COUNT(*) FROM album_keys k WHERE NOT EXISTS (SELECT 1 FROM remote_art r WHERE r.kind = 'genres' AND r.key = k.key)
                        AND NOT EXISTS (SELECT 1 FROM tracks t JOIN track_genres g ON g.track_id = t.id WHERE t.album_id = k.album_id))",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn genre_splitting() {
        assert_eq!(split_genres("Rock; Pop"), ["Rock", "Pop"]);
        assert_eq!(split_genres("Rock/Pop / rock"), ["Rock", "Pop"]);
        assert_eq!(split_genres("Folk, World, & Country"), ["Folk, World, & Country"]);
        assert_eq!(split_genres("(17)"), Vec::<String>::new());
        assert_eq!(split_genres("Electronic\0Ambient"), ["Electronic", "Ambient"]);
        assert_eq!(split_genres("  Hip  Hop "), ["Hip Hop"]);
    }

    #[test]
    fn genre_titles() {
        assert_eq!(genre_title("alternative rock"), "Alternative Rock");
        assert_eq!(genre_title("hip-hop"), "Hip-Hop");
        assert_eq!(genre_title("r&b"), "R&B");
        assert_eq!(genre_title("uk garage"), "UK Garage");
        assert_eq!(genre_title("k-pop"), "K-Pop");
        assert_eq!(genre_title("lo-fi"), "Lo-Fi");
    }
}
