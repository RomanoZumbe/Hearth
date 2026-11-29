//! Mixes, a Hearth plugin (autoplaylists plan, phases 3–5): smart playlists, mixes from your
//! listening, mood mixes and "more like this" radio, shown on "For you".
//!
//! - **Library and history** come from the plugin's read-only `hearth` schema (`library.read`,
//!   `history.read`): tracks, albums, artists, genre tags, favourites and plays. They are loaded
//!   once per instance and again after a library scan.
//! - **Smart playlists** are saved searches in Hearth's search language, evaluated through
//!   `/api/query` (with `fav_of` so `fav:` means the owner's favourites), sorted and limited.
//! - **Mixes** (On repeat, Forgotten favourites, Discover, Daily mixes, mood mixes) are made per
//!   person and kept in the plugin's own database; they are made again after 20 hours or every
//!   night at 04:00 (`tick`), or on `POST /refresh`.
//! - **Radio** finds similar tracks (shared artists, genres, era, sound when Hearth has sound
//!   features, tracks played in the same sessions), drifts slowly with what it played, avoids
//!   repeats, and is steered by "more/less like this" and skips. Hearth queues its first batch
//!   with the listener's rights; the plugin tops the queue up (`zones.control`).
//!
//! Routes (`/api/plugins/mixes/r/…`), anyone who may use the plugin:
//! - `GET /foryou`, `GET /foryou/<item>/tracks`: the rows on "For you" and an item's tracks
//!   (`[backend] foryou`; Hearth plays them through `/api/foryou/plugins/mixes/<item>/play`);
//! - `GET /smart`, `POST /smart`, `PUT|DELETE /smart/<id>`, `GET /smart/<id>/tracks`,
//!   `POST /smart/preview`;
//! - `POST /refresh` (your mixes, now);
//! - `GET /radio/seed?kind=track|album|artist&id=…`: a first batch for a new radio;
//!   `POST /radio/follow {zone, seed, tracks}`, `POST /radio/stop {zone}`,
//!   `POST /radio/steer {zone, track, more}`, `GET /radio/<zone>`.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

use hearth_plugin::serde_json::{json, Value};
use hearth_plugin::*;

// ---------- small helpers ----------

fn now_ms() -> i64 {
    db::query("SELECT CAST(strftime('%s','now') AS INTEGER) * 1000", &[]).ok().and_then(|r| r.rows.first().and_then(|x| x[0].as_i64())).unwrap_or(0)
}

const DAY: i64 = 86_400_000;

fn setting_num(key: &str, default: f64) -> f64 {
    settings()[key].as_f64().unwrap_or(default)
}

/// A small deterministic generator (xorshift), seeded per day, person and mix.
struct Rng(u64);
impl Rng {
    fn new(seed: u64) -> Rng {
        Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn unit(&mut self) -> f64 {
        (self.next() % 1_000_000) as f64 / 1_000_000.0
    }
    fn shuffle<T>(&mut self, v: &mut [T]) {
        for i in (1..v.len()).rev() {
            let j = (self.next() % (i as u64 + 1)) as usize;
            v.swap(i, j);
        }
    }
}

fn hash(s: &str) -> u64 {
    s.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3))
}

fn enc(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn ids_json(v: &[i64]) -> String {
    json!(v).to_string()
}

fn parse_ids(v: &Value) -> Vec<i64> {
    match v {
        Value::String(s) => serde_json::from_str::<Vec<i64>>(s).unwrap_or_default(),
        Value::Array(a) => a.iter().filter_map(Value::as_i64).collect(),
        _ => vec![],
    }
}

fn err(status: u16, msg: &str) -> String {
    respond(status, &json!({ "error": msg }))
}

// ---------- the library, cached per instance ----------

#[derive(Clone, Default)]
struct Track {
    id: i64,
    album_id: i64,
    year: Option<i64>,
    duration_ms: i64,
    title: String,
    artist: String,
    artists: Vec<i64>,
    genres: Vec<String>,
    /// From Hearth's sound features when it has them (autoplaylists plan, phase 1).
    bpm: Option<f64>,
    energy: Option<f64>,
    dance: Option<f64>,
    /// Hearth's moods for the track (None: not analysed yet).
    moods: Option<Vec<String>>,
}

#[derive(Default)]
struct Library {
    tracks: Vec<Track>,
    by_id: HashMap<i64, usize>,
    loaded: bool,
    features: bool,
}

thread_local! {
    static LIB: RefCell<Library> = RefCell::new(Library::default());
}

fn split_genres(g: &str) -> Vec<String> {
    g.split([';', ',', '/']).map(|x| x.trim().to_lowercase()).filter(|x| !x.is_empty() && x.len() < 60).collect()
}

fn load_library() -> Result<Library, Error> {
    let mut lib = Library::default();
    let mut offset = 0;
    loop {
        let r = db::query(
            "SELECT t.id, t.album_id, a.year, t.duration_ms, t.title, t.artist, COALESCE(t.genre, '')
               FROM hearth.tracks t JOIN hearth.albums a ON a.id = t.album_id ORDER BY t.id LIMIT 5000 OFFSET ?1",
            &[json!(offset)],
        )?;
        let n = r.rows.len();
        for row in r.rows {
            let t = Track {
                id: row[0].as_i64().unwrap_or(0),
                album_id: row[1].as_i64().unwrap_or(0),
                year: row[2].as_i64(),
                duration_ms: row[3].as_i64().unwrap_or(0),
                title: row[4].as_str().unwrap_or("").to_string(),
                artist: row[5].as_str().unwrap_or("").to_string(),
                genres: split_genres(row[6].as_str().unwrap_or("")),
                ..Track::default()
            };
            lib.by_id.insert(t.id, lib.tracks.len());
            lib.tracks.push(t);
        }
        if n < 5000 {
            break;
        }
        offset += 5000;
    }
    let mut offset = 0;
    loop {
        let r = db::query("SELECT track_id, artist_id FROM hearth.track_artists ORDER BY track_id LIMIT 9000 OFFSET ?1", &[json!(offset)])?;
        let n = r.rows.len();
        for row in r.rows {
            if let (Some(t), Some(a)) = (row[0].as_i64(), row[1].as_i64()) {
                if let Some(&i) = lib.by_id.get(&t) {
                    lib.tracks[i].artists.push(a);
                }
            }
        }
        if n < 9000 {
            break;
        }
        offset += 9000;
    }
    // genre tags on albums and tracks (made from genres, or added by hand in a genre category)
    if let Ok(r) = db::query(
        "SELECT l.kind, l.key, lower(g.name) FROM hearth.tag_links l JOIN hearth.tags g ON g.id = l.tag_id
          JOIN hearth.tag_categories c ON c.id = g.category_id WHERE (g.genre = 1 OR c.kind = 'genre') AND l.kind IN ('album', 'track') LIMIT 10000",
        &[],
    ) {
        let mut by_album: HashMap<i64, Vec<String>> = HashMap::new();
        for row in r.rows {
            let (kind, key, name) = (row[0].as_str().unwrap_or(""), row[1].as_str().unwrap_or(""), row[2].as_str().unwrap_or("").to_string());
            let Ok(id) = key.parse::<i64>() else { continue };
            if kind == "album" {
                by_album.entry(id).or_default().push(name);
            } else if let Some(&i) = lib.by_id.get(&id) {
                lib.tracks[i].genres.push(name);
            }
        }
        for t in &mut lib.tracks {
            if let Some(g) = by_album.get(&t.album_id) {
                t.genres.extend(g.iter().cloned());
            }
            t.genres.sort();
            t.genres.dedup();
        }
    }
    // sound features, when Hearth has them (the core analysis, autoplaylists phase 1)
    // (`track_analysis` gains these columns with analysis version 3; before that the query
    // fails and the mixes go by genres alone)
    // (in pages: a plugin's query returns at most 10 000 rows)
    let mut after = 0;
    while let Ok(r) = db::query(
        "SELECT t.id, a.bpm, a.energy, a.danceability, a.moods FROM hearth.track_analysis a JOIN hearth.tracks t ON t.path = a.path
          WHERE a.status = 'ok' AND a.energy IS NOT NULL AND t.id > ?1 ORDER BY t.id LIMIT 5000",
        &[json!(after)],
    ) {
        let n = r.rows.len();
        lib.features |= n > 0;
        after = r.rows.last().and_then(|x| x[0].as_i64()).unwrap_or(after);
        for row in r.rows {
            if let Some(&i) = row[0].as_i64().and_then(|t| lib.by_id.get(&t)) {
                let t = &mut lib.tracks[i];
                t.bpm = row[1].as_f64();
                t.energy = row[2].as_f64();
                t.dance = row[3].as_f64();
                t.moods = Some(row[4].as_str().unwrap_or("").split(',').map(|m| m.trim().to_lowercase()).filter(|m| !m.is_empty()).collect());
            }
        }
        if n < 5000 {
            break;
        }
    }
    lib.loaded = true;
    Ok(lib)
}

fn with_lib<R>(f: impl FnOnce(&Library) -> R) -> Result<R, Error> {
    let loaded = LIB.with(|l| l.borrow().loaded);
    if !loaded {
        let lib = load_library()?;
        LIB.with(|l| *l.borrow_mut() = lib);
    }
    Ok(LIB.with(|l| f(&l.borrow())))
}

fn forget_library() {
    LIB.with(|l| *l.borrow_mut() = Library::default());
}

// ---------- listening history ----------

/// `AND (user filter)` for plays: a person's own, or everyone's for the household (0).
fn person_filter(person: i64) -> String {
    if person == 0 {
        String::new()
    } else {
        format!(" AND COALESCE(user_id, 0) = {person}")
    }
}

#[derive(Default)]
struct History {
    /// track → counted plays (ever), last counted play (ms), skips.
    plays: HashMap<i64, (i64, i64, i64)>,
    recent30: HashMap<i64, i64>,
    favs: HashSet<i64>,
}

fn history(person: i64, now: i64) -> Result<History, Error> {
    let mut h = History::default();
    let f = person_filter(person);
    let r = db::query(
        &format!(
            "SELECT track_id, SUM(counted), MAX(CASE WHEN counted = 1 THEN started END), SUM(skipped),
                    SUM(CASE WHEN counted = 1 AND started > ?1 THEN 1 ELSE 0 END)
               FROM hearth.plays WHERE track_id IS NOT NULL AND kind = 'library'{f} GROUP BY track_id LIMIT 10000"
        ),
        &[json!(now - 30 * DAY)],
    )?;
    for row in r.rows {
        let Some(t) = row[0].as_i64() else { continue };
        h.plays.insert(t, (row[1].as_i64().unwrap_or(0), row[2].as_i64().unwrap_or(0), row[3].as_i64().unwrap_or(0)));
        let c30 = row[4].as_i64().unwrap_or(0);
        if c30 > 0 {
            h.recent30.insert(t, c30);
        }
    }
    let r = db::query("SELECT t.id FROM hearth.favorites f JOIN hearth.tracks t ON t.path = f.key WHERE f.kind = 'track' AND f.user_id = ?1 LIMIT 10000", &[json!(person)])?;
    for row in r.rows {
        if let Some(t) = row[0].as_i64() {
            h.favs.insert(t);
        }
    }
    Ok(h)
}

/// The people who listened (and 0, the household).
fn persons() -> Vec<i64> {
    let mut v = vec![0];
    if let Ok(r) = db::query("SELECT DISTINCT user_id FROM hearth.plays WHERE user_id IS NOT NULL AND user_id > 0 LIMIT 1000", &[]) {
        v.extend(r.rows.iter().filter_map(|x| x[0].as_i64()));
    }
    v
}

// ---------- variety and covers ----------

/// No track twice, no artist more than twice in a row, often-skipped tracks left out, at most
/// `size` tracks. Order is kept as far as the rules allow.
fn vary(lib: &Library, list: &[i64], hist: Option<&History>, size: usize) -> Vec<i64> {
    let mut seen = HashSet::new();
    let mut pending: Vec<i64> = Vec::new();
    for &t in list {
        if !lib.by_id.contains_key(&t) || !seen.insert(t) {
            continue;
        }
        if let Some((counted, _, skips)) = hist.and_then(|h| h.plays.get(&t)) {
            if *skips >= 2 && skips > counted {
                continue;
            }
        }
        pending.push(t);
    }
    let artist = |t: i64| lib.by_id.get(&t).map(|&i| lib.tracks[i].artist.to_lowercase()).unwrap_or_default();
    let mut out: Vec<i64> = Vec::new();
    while !pending.is_empty() && out.len() < size {
        let n = out.len();
        let blocked = n >= 2 && artist(out[n - 1]) == artist(out[n - 2]);
        let pos = if blocked { pending.iter().position(|&t| artist(t) != artist(out[n - 1])) } else { Some(0) };
        // only that artist is left: the rule gives way (a mix of one artist is still a mix)
        out.push(pending.remove(pos.unwrap_or(0)));
    }
    out
}

fn covers(lib: &Library, list: &[i64]) -> Vec<i64> {
    let mut v: Vec<i64> = Vec::new();
    for t in list {
        if let Some(&i) = lib.by_id.get(t) {
            let a = lib.tracks[i].album_id;
            if !v.contains(&a) {
                v.push(a);
            }
            if v.len() == 4 {
                break;
            }
        }
    }
    v
}

// ---------- moods ----------

const MOODS: &[(&str, &str)] = &[("calm", "Calm"), ("focus", "Focus"), ("energetic", "Energetic"), ("party", "Party")];

/// Genre words that hint at a mood when there are no sound features (or as a tie-breaker).
fn genre_mood(g: &str) -> Option<&'static str> {
    let has = |w: &[&str]| w.iter().any(|x| g.contains(x));
    if has(&["ambient", "classical", "acoustic", "folk", "chill", "lounge", "new age", "piano", "sleep"]) {
        Some("calm")
    } else if has(&["instrumental", "soundtrack", "post-rock", "minimal", "lo-fi", "lofi", "jazz", "score"]) {
        Some("focus")
    } else if has(&["dance", "disco", "house", "techno", "edm", "funk", "hip hop", "hip-hop", "pop", "reggaeton", "trance"]) {
        Some("party")
    } else if has(&["rock", "metal", "punk", "drum", "hardcore", "electro", "grunge"]) {
        Some("energetic")
    } else {
        None
    }
}

/// Whether a track fits a mood: Hearth's own moods once it has analysed the track (relative to
/// the library; a track can have several or none), the genres before that.
fn has_mood(t: &Track, mood: &str) -> bool {
    match &t.moods {
        Some(m) => m.iter().any(|x| x == mood),
        None => t.genres.iter().find_map(|g| genre_mood(g)) == Some(mood),
    }
}

// ---------- making the mixes ----------

struct Mix {
    key: String,
    title: String,
    subtitle: String,
    kind: &'static str,
    tracks: Vec<i64>,
}

fn make_mixes(person: i64, now: i64) -> Result<Vec<Mix>, Error> {
    let size = setting_num("mix_size", 50.0).clamp(10.0, 200.0) as usize;
    let want_moods = settings()["moods"].as_bool().unwrap_or(true);
    let hist = history(person, now)?;
    let day = (now / DAY) as u64;
    with_lib(|lib| {
        let mut out: Vec<Mix> = Vec::new();
        let rng = |key: &str| Rng::new(day ^ (person as u64).wrapping_mul(31) ^ hash(key));
        // taste: genres and artists weighted by plays (favourites count as three plays)
        let mut genre_w: HashMap<String, f64> = HashMap::new();
        let mut artist_w: HashMap<String, f64> = HashMap::new();
        let weight = |t: i64| hist.plays.get(&t).map(|p| p.0 as f64).unwrap_or(0.0) + if hist.favs.contains(&t) { 3.0 } else { 0.0 };
        for t in hist.plays.keys().chain(hist.favs.iter()) {
            if let Some(&i) = lib.by_id.get(t) {
                let w = weight(*t);
                for g in &lib.tracks[i].genres {
                    *genre_w.entry(g.clone()).or_default() += w;
                }
                *artist_w.entry(lib.tracks[i].artist.to_lowercase()).or_default() += w;
            }
        }
        // On repeat: the most played in 30 days
        let mut rep: Vec<(i64, i64)> = hist.recent30.iter().map(|(&t, &c)| (t, c)).filter(|x| x.1 >= 2).collect();
        rep.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        let list = vary(lib, &rep.iter().map(|x| x.0).collect::<Vec<_>>(), Some(&hist), size);
        if list.len() >= 5 {
            out.push(Mix { key: "onrepeat".into(), title: "On repeat".into(), subtitle: "What you've played most lately".into(), kind: "mix", tracks: list });
        }
        // Forgotten favourites: played a lot or favourites, not in 90 days
        let mut forgot: Vec<(i64, f64)> = Vec::new();
        for (&t, &(c, last, _)) in &hist.plays {
            if c >= 3 && last < now - 90 * DAY {
                forgot.push((t, c as f64));
            }
        }
        for &t in &hist.favs {
            let last = hist.plays.get(&t).map(|p| p.1).unwrap_or(0);
            if last < now - 90 * DAY && !forgot.iter().any(|x| x.0 == t) {
                forgot.push((t, 3.0));
            }
        }
        forgot.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
        let mut fl: Vec<i64> = forgot.iter().map(|x| x.0).collect();
        let cut = fl.len().min(size * 2);
        rng("forgotten").shuffle(&mut fl[..cut]);
        let list = vary(lib, &fl, Some(&hist), size);
        if list.len() >= 5 {
            out.push(Mix { key: "forgotten".into(), title: "Forgotten favourites".into(), subtitle: "Loved once, not heard for a while".into(), kind: "mix", tracks: list });
        }
        // Discover in your library: rarely or never played, fits your taste
        if !genre_w.is_empty() {
            let mut r = rng("discover");
            let mut cand: Vec<(i64, f64)> = lib
                .tracks
                .iter()
                .filter(|t| hist.plays.get(&t.id).map(|p| p.0).unwrap_or(0) <= 1)
                .map(|t| {
                    let g: f64 = t.genres.iter().map(|g| genre_w.get(g).copied().unwrap_or(0.0)).sum();
                    let known = artist_w.contains_key(&t.artist.to_lowercase());
                    (t.id, g + if known { 0.5 } else { 1.0 } * g.min(1.0) + r.unit() * 0.3)
                })
                .filter(|x| x.1 > 0.3)
                .collect();
            cand.sort_by(|a, b| b.1.total_cmp(&a.1));
            let list = vary(lib, &cand.iter().map(|x| x.0).collect::<Vec<_>>(), Some(&hist), size);
            if list.len() >= 5 {
                out.push(Mix { key: "discover".into(), title: "Discover in your library".into(), subtitle: "Rarely played, close to what you like".into(), kind: "mix", tracks: list });
            }
        }
        // Daily mixes 1–3: your three biggest styles, favourites with nearby unplayed tracks
        let mut top: Vec<(String, f64)> = genre_w.iter().map(|(g, w)| (g.clone(), *w)).collect();
        top.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
        for (n, (g, _)) in top.iter().take(3).enumerate() {
            let key = format!("daily{}", n + 1);
            let mut r = rng(&key);
            let mut liked: Vec<i64> = Vec::new();
            let mut fresh: Vec<i64> = Vec::new();
            for t in &lib.tracks {
                if !t.genres.contains(g) {
                    continue;
                }
                if weight(t.id) >= 2.0 {
                    liked.push(t.id);
                } else {
                    fresh.push(t.id);
                }
            }
            r.shuffle(&mut liked);
            r.shuffle(&mut fresh);
            let mut merged = Vec::new();
            let (mut a, mut b) = (liked.into_iter(), fresh.into_iter());
            // about three favourites to two new ones
            loop {
                let mut any = false;
                for _ in 0..3 {
                    if let Some(x) = a.next() {
                        merged.push(x);
                        any = true;
                    }
                }
                for _ in 0..2 {
                    if let Some(x) = b.next() {
                        merged.push(x);
                        any = true;
                    }
                }
                if !any || merged.len() > size * 2 {
                    break;
                }
            }
            let list = vary(lib, &merged, Some(&hist), size);
            if list.len() >= 5 {
                out.push(Mix { key, title: format!("Daily mix {}", n + 1), subtitle: title_case(g), kind: "mix", tracks: list });
            }
        }
        // Mood mixes: from the sound (or genres), your artists first
        if want_moods {
            for (m, title) in MOODS {
                let mut r = rng(m);
                let mut cand: Vec<(i64, f64)> =
                    lib.tracks.iter().filter(|t| has_mood(t, m)).map(|t| (t.id, artist_w.get(&t.artist.to_lowercase()).copied().unwrap_or(0.0).min(5.0) + r.unit() * 3.0)).collect();
                cand.sort_by(|a, b| b.1.total_cmp(&a.1));
                let list = vary(lib, &cand.iter().map(|x| x.0).collect::<Vec<_>>(), Some(&hist), size);
                if list.len() >= 8 {
                    let sub = if lib.features { "From the sound of your music" } else { "From the genres of your music" };
                    out.push(Mix { key: format!("mood-{m}"), title: (*title).into(), subtitle: sub.into(), kind: "mood", tracks: list });
                }
            }
        }
        out
    })
}

fn title_case(s: &str) -> String {
    s.split(' ')
        .map(|w| {
            let mut c = w.chars();
            c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn store_mixes(person: i64, now: i64) -> Result<usize, Error> {
    let mixes = make_mixes(person, now)?;
    db::exec("DELETE FROM mixes WHERE person = ?1", &[json!(person)])?;
    for (pos, m) in mixes.iter().enumerate() {
        let cov = with_lib(|lib| covers(lib, &m.tracks))?;
        db::exec(
            "INSERT INTO mixes(person, key, title, subtitle, kind, tracks, covers, position, generated) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            &[json!(person), json!(m.key), json!(m.title), json!(m.subtitle), json!(m.kind), json!(ids_json(&m.tracks)), json!(ids_json(&cov)), json!(pos), json!(now)],
        )?;
    }
    Ok(mixes.len())
}

/// Make a person's mixes when they are missing or older than 20 hours.
fn ensure_mixes(person: i64, now: i64) -> Result<(), Error> {
    let r = db::query("SELECT MAX(generated), COUNT(*) FROM mixes WHERE person = ?1", &[json!(person)])?;
    let last = r.rows.first().and_then(|x| x[0].as_i64()).unwrap_or(0);
    if now - last > 20 * 3_600_000 {
        store_mixes(person, now)?;
    }
    Ok(())
}

// ---------- smart playlists ----------

#[derive(Clone)]
struct Smart {
    id: i64,
    owner: i64,
    name: String,
    query: String,
    sort: String,
    limit_count: Option<i64>,
    limit_minutes: Option<i64>,
    shared: bool,
}

const SORTS: &[&str] = &["random", "title", "artist", "added", "year", "plays", "least_played", "tempo"];

fn smart_row(row: &[Value]) -> Smart {
    Smart {
        id: row[0].as_i64().unwrap_or(0),
        owner: row[1].as_i64().unwrap_or(0),
        name: row[2].as_str().unwrap_or("").into(),
        query: row[3].as_str().unwrap_or("").into(),
        sort: row[4].as_str().unwrap_or("random").into(),
        limit_count: row[5].as_i64(),
        limit_minutes: row[6].as_i64(),
        shared: row[7].as_i64().unwrap_or(0) != 0,
    }
}

const SMART_COLS: &str = "id, owner, name, query, sort, limit_count, limit_minutes, shared";

fn smart_visible(person: i64) -> Result<Vec<Smart>, Error> {
    let r = db::query(&format!("SELECT {SMART_COLS} FROM smartlists WHERE owner = ?1 OR shared = 1 ORDER BY lower(name)"), &[json!(person)])?;
    Ok(r.rows.iter().map(|x| smart_row(x)).collect())
}

fn smart_get(id: i64) -> Result<Option<Smart>, Error> {
    let r = db::query(&format!("SELECT {SMART_COLS} FROM smartlists WHERE id = ?1"), &[json!(id)])?;
    Ok(r.rows.first().map(|x| smart_row(x)))
}

fn smart_json(s: &Smart, person: i64) -> Value {
    json!({ "id": s.id, "name": s.name, "query": s.query, "sort": s.sort, "limit_count": s.limit_count, "limit_minutes": s.limit_minutes,
            "shared": s.shared, "mine": s.owner == person })
}

/// Evaluate a smart playlist: Hearth's search, then the sort and the limit. Err: the search's
/// own error message (shown under the editor).
fn evaluate(s: &Smart, now: i64) -> Result<Result<Vec<i64>, String>, Error> {
    let v = get(&format!("/api/query?q={}&limit=2000&fav_of={}", enc(&s.query), s.owner))?;
    if let Some(e) = v["error"].as_str() {
        return Ok(Err(e.to_string()));
    }
    let mut ids: Vec<i64> = v["tracks"].as_array().map(|a| a.iter().filter_map(|t| t["id"].as_i64()).collect()).unwrap_or_default();
    let hist = if s.sort == "plays" || s.sort == "least_played" { Some(history(s.owner, now)?) } else { None };
    with_lib(|lib| {
        let t = |id: &i64| lib.by_id.get(id).map(|&i| &lib.tracks[i]);
        match s.sort.as_str() {
            "title" => ids.sort_by_key(|i| t(i).map(|x| x.title.to_lowercase()).unwrap_or_default()),
            "artist" => ids.sort_by_key(|i| t(i).map(|x| (x.artist.to_lowercase(), x.album_id, x.id)).unwrap_or_default()),
            "added" => ids.sort_by(|a, b| b.cmp(a)),
            "year" => ids.sort_by_key(|i| std::cmp::Reverse(t(i).and_then(|x| x.year).unwrap_or(0))),
            "plays" | "least_played" => {
                let h = hist.as_ref().unwrap();
                let c = |i: &i64| h.plays.get(i).map(|p| p.0).unwrap_or(0);
                if s.sort == "plays" {
                    ids.sort_by_key(|i| std::cmp::Reverse(c(i)));
                } else {
                    ids.sort_by_key(c);
                }
            }
            "tempo" => ids.sort_by(|a, b| t(a).and_then(|x| x.bpm).unwrap_or(0.0).total_cmp(&t(b).and_then(|x| x.bpm).unwrap_or(0.0))),
            _ => Rng::new(now as u64 ^ hash(&s.query)).shuffle(&mut ids),
        }
        if let Some(n) = s.limit_count.filter(|n| *n > 0) {
            ids.truncate(n as usize);
        }
        if let Some(m) = s.limit_minutes.filter(|m| *m > 0) {
            let mut total = 0;
            let cut = ids.iter().position(|i| {
                total += t(i).map(|x| x.duration_ms).unwrap_or(0);
                total > m * 60_000
            });
            if let Some(p) = cut {
                ids.truncate(p.max(1));
            }
        }
    })?;
    Ok(Ok(ids))
}

/// A smart playlist from a request body (validated).
fn smart_from(body: &Value, owner: i64) -> Result<Smart, String> {
    let name = body["name"].as_str().unwrap_or("").trim().to_string();
    let query = body["query"].as_str().unwrap_or("").trim().to_string();
    if name.is_empty() || name.chars().count() > 80 {
        return Err("name: 1 to 80 characters".into());
    }
    if query.is_empty() || query.len() > 1000 {
        return Err("query: a search (at most 1000 characters)".into());
    }
    let sort = body["sort"].as_str().unwrap_or("random").to_string();
    if !SORTS.contains(&sort.as_str()) {
        return Err(format!("sort: one of {}", SORTS.join(", ")));
    }
    let lim = |k: &str, max: i64| body[k].as_i64().filter(|n| *n > 0).map(|n| n.min(max));
    Ok(Smart { id: 0, owner, name, query, sort, limit_count: lim("limit_count", 2000), limit_minutes: lim("limit_minutes", 24 * 60), shared: body["shared"].as_bool().unwrap_or(false) })
}

// ---------- radio: similarity ----------

#[derive(Default)]
struct Profile {
    artists: HashMap<i64, f64>,
    genres: HashMap<String, f64>,
    year: (f64, f64),
    bpm: (f64, f64),
    energy: (f64, f64),
}

impl Profile {
    fn add(&mut self, t: &Track, w: f64) {
        for a in &t.artists {
            *self.artists.entry(*a).or_default() += w;
        }
        for g in &t.genres {
            *self.genres.entry(g.clone()).or_default() += w;
        }
        if let Some(y) = t.year {
            self.year.0 += y as f64 * w;
            self.year.1 += w;
        }
        if let Some(b) = t.bpm {
            self.bpm.0 += b * w;
            self.bpm.1 += w;
        }
        if let Some(e) = t.energy {
            self.energy.0 += e * w;
            self.energy.1 += w;
        }
    }
    fn score(&self, t: &Track) -> f64 {
        let atot: f64 = self.artists.values().sum::<f64>().max(1e-9);
        let gtot: f64 = self.genres.values().sum::<f64>().max(1e-9);
        let a: f64 = t.artists.iter().map(|x| self.artists.get(x).copied().unwrap_or(0.0)).sum::<f64>() / atot;
        let g: f64 = t.genres.iter().map(|x| self.genres.get(x).copied().unwrap_or(0.0)).sum::<f64>() / gtot;
        let era = match (t.year, self.year.1 > 0.0) {
            (Some(y), true) => (1.0 - (y as f64 - self.year.0 / self.year.1).abs() / 15.0).max(0.0),
            _ => 0.3,
        };
        let mut sound = 0.0;
        if let (Some(b), true) = (t.bpm, self.bpm.1 > 0.0) {
            sound += (1.0 - (b - self.bpm.0 / self.bpm.1).abs() / 40.0).max(0.0) * 0.5;
        }
        if let (Some(e), true) = (t.energy, self.energy.1 > 0.0) {
            sound += (1.0 - (e - self.energy.0 / self.energy.1).abs() * 2.0).max(0.0) * 0.5;
        }
        3.0 * a.min(1.0) + 2.5 * g.min(1.0) + 0.8 * era + 1.5 * sound
    }
}

/// Tracks played within two hours of the given ones (by anyone): co-listening counts.
fn colistened(tracks: &[i64]) -> HashMap<i64, f64> {
    let mut out = HashMap::new();
    if tracks.is_empty() {
        return out;
    }
    let list = tracks.iter().take(20).map(|t| t.to_string()).collect::<Vec<_>>().join(",");
    if let Ok(r) = db::query(
        &format!(
            "SELECT p2.track_id, COUNT(*) FROM hearth.plays p1 JOIN hearth.plays p2
               ON p2.started BETWEEN p1.started - 7200000 AND p1.started + 7200000 AND p2.track_id != p1.track_id
             WHERE p1.track_id IN ({list}) AND p2.track_id IS NOT NULL GROUP BY p2.track_id ORDER BY 2 DESC LIMIT 300"
        ),
        &[],
    ) {
        let max = r.rows.first().and_then(|x| x[1].as_f64()).unwrap_or(1.0).max(1.0);
        for row in r.rows {
            if let (Some(t), Some(c)) = (row[0].as_i64(), row[1].as_f64()) {
                out.insert(t, c / max);
            }
        }
    }
    out
}

/// The seed's own tracks: a track, an album's tracks, an artist's tracks.
fn seed_tracks(lib: &Library, kind: &str, id: i64) -> Vec<i64> {
    match kind {
        "album" => lib.tracks.iter().filter(|t| t.album_id == id).map(|t| t.id).collect(),
        "artist" => lib.tracks.iter().filter(|t| t.artists.contains(&id)).map(|t| t.id).collect(),
        _ => lib.by_id.contains_key(&id).then_some(vec![id]).unwrap_or_default(),
    }
}

/// The next `n` radio tracks for a seed, the recent ones (drift and no repeats), and steering.
fn radio_pick(seed: &Value, recent: &[i64], liked: &[i64], disliked: &[i64], n: usize, salt: u64) -> Result<Vec<i64>, Error> {
    let kind = seed["kind"].as_str().unwrap_or("track").to_string();
    let id = seed["id"].as_i64().unwrap_or(0);
    let co_base: Vec<i64> = with_lib(|lib| seed_tracks(lib, &kind, id))?.into_iter().chain(recent.iter().rev().take(5).copied()).collect();
    let co = colistened(&co_base);
    with_lib(|lib| {
        let tr = |t: &i64| lib.by_id.get(t).map(|&i| &lib.tracks[i]);
        let mut p = Profile::default();
        let seeds = seed_tracks(lib, &kind, id);
        let sw = 1.0 / (seeds.len().max(1) as f64).sqrt();
        for t in &seeds {
            if let Some(x) = tr(t) {
                p.add(x, sw * 2.0);
            }
        }
        // drift: what it played lately pulls a little, so it wanders instead of repeating
        for t in recent.iter().rev().take(5) {
            if let Some(x) = tr(t) {
                p.add(x, 0.5);
            }
        }
        for t in liked {
            if let Some(x) = tr(t) {
                p.add(x, 1.0);
            }
        }
        let mut neg = Profile::default();
        for t in disliked {
            if let Some(x) = tr(t) {
                neg.add(x, 1.0);
            }
        }
        let skip: HashSet<i64> = recent.iter().chain(disliked.iter()).copied().collect();
        let mut rng = Rng::new(salt);
        let mut scored: Vec<(i64, f64)> = lib
            .tracks
            .iter()
            .filter(|t| !skip.contains(&t.id))
            .map(|t| {
                let s = p.score(t) + 1.5 * co.get(&t.id).copied().unwrap_or(0.0) - if disliked.is_empty() { 0.0 } else { 2.0 * neg.score(t) / 7.8 } + rng.unit() * 0.4;
                (t.id, s)
            })
            .collect();
        scored.sort_by(|a, b| b.1.total_cmp(&a.1));
        // variety: no artist three times running (counting what it played last)
        let artist = |t: &i64| tr(t).map(|x| x.artist.to_lowercase()).unwrap_or_default();
        let mut tail: Vec<String> = recent.iter().rev().take(2).map(artist).collect();
        // each time the best one left that the rule allows (only that artist left: it gives way)
        let mut pending: Vec<i64> = scored.iter().take(n * 20).map(|x| x.0).collect();
        let mut out = Vec::new();
        while out.len() < n && !pending.is_empty() {
            let blocked = |t: &i64| tail.len() >= 2 && tail[0] == tail[1] && artist(t) == tail[0];
            let i = pending.iter().position(|t| !blocked(t)).unwrap_or(0);
            let t = pending.remove(i);
            tail.insert(0, artist(&t));
            out.push(t);
        }
        out
    })
}

fn radio_get(zone: &str) -> Result<Option<(Value, Vec<i64>, Vec<i64>, Vec<i64>, i64)>, Error> {
    let r = db::query("SELECT seed, recent, liked, disliked, person FROM radios WHERE zone = ?1", &[json!(zone)])?;
    Ok(r.rows.first().map(|x| (serde_json::from_str(x[0].as_str().unwrap_or("{}")).unwrap_or(Value::Null), parse_ids(&x[1]), parse_ids(&x[2]), parse_ids(&x[3]), x[4].as_i64().unwrap_or(0))))
}

fn keep_last(mut v: Vec<i64>, n: usize) -> Vec<i64> {
    if v.len() > n {
        v.drain(..v.len() - n);
    }
    v
}

/// Top up a zone's queue when the radio follows it and fewer than five tracks are left.
fn top_up(zone: &Value) -> Result<(), Error> {
    let Some(zid) = zone["id"].as_str() else { return Ok(()) };
    let Some((seed, recent, liked, disliked, _)) = radio_get(zid)? else { return Ok(()) };
    let queue = zone["queue"].as_array().cloned().unwrap_or_default();
    let idx = zone["index"].as_u64();
    // someone played something else (the queue was replaced or cleared, so the radio's last
    // track is gone from it): the radio stops following. Adding to the queue keeps it going.
    let in_queue = |t: i64| queue.iter().any(|q| q["track_id"].as_i64() == Some(t));
    if recent.last().is_some_and(|&t| !in_queue(t)) {
        db::exec("DELETE FROM radios WHERE zone = ?1", &[json!(zid)])?;
        return Ok(());
    }
    let left = idx.map(|i| queue.len().saturating_sub(i as usize + 1)).unwrap_or(queue.len());
    if left >= 5 || zone["state"].as_str() == Some("stopped") {
        return Ok(());
    }
    let n = setting_num("radio_batch", 10.0).clamp(3.0, 30.0) as usize;
    let next = radio_pick(&seed, &recent, &liked, &disliked, n, recent.len() as u64 ^ hash(zid))?;
    if next.is_empty() {
        return Ok(());
    }
    // Hearth's rules apply (the plugin acts like a user): when the zone refuses (its limits, a
    // view-only zone) or party mode turns it into a request, the radio stops instead of asking
    // again on every change
    match zones::post(zid, "queue", &json!({ "track_ids": next, "mode": "append" })) {
        Ok(v) if v.get("requested").is_none() => {}
        Ok(_) => {
            info(&format!("radio in {zid}: party mode is on, so the guests decide; the radio stops"));
            db::exec("DELETE FROM radios WHERE zone = ?1", &[json!(zid)])?;
            return Ok(());
        }
        Err(e) => {
            warn(&format!("radio in {zid}: {e}; the radio stops"));
            db::exec("DELETE FROM radios WHERE zone = ?1", &[json!(zid)])?;
            return Ok(());
        }
    }
    let mut rec = recent.clone();
    rec.extend(&next);
    db::exec("UPDATE radios SET recent = ?2 WHERE zone = ?1", &[json!(zid), json!(ids_json(&keep_last(rec, 200)))])?;
    Ok(())
}

// ---------- "For you" ----------

fn person_of(req: &Request) -> i64 {
    req.user_id().unwrap_or(0)
}

fn foryou_rows(person: i64, now: i64) -> Result<Value, Error> {
    ensure_mixes(person, now)?;
    let r = db::query("SELECT key, title, subtitle, kind, tracks, covers FROM mixes WHERE person = ?1 ORDER BY position", &[json!(person)])?;
    let mut mixes = Vec::new();
    let mut moods = Vec::new();
    for row in &r.rows {
        let tracks = parse_ids(&row[4]);
        let minutes = with_lib(|lib| tracks.iter().filter_map(|t| lib.by_id.get(t).map(|&i| lib.tracks[i].duration_ms)).sum::<i64>() / 60_000)?;
        let item = json!({ "id": format!("mix-{}", row[0].as_str().unwrap_or("")), "title": row[1], "subtitle": row[2], "kind": "mix",
                           "covers": parse_ids(&row[5]), "count": tracks.len(), "minutes": minutes });
        if row[3].as_str() == Some("mood") {
            moods.push(item);
        } else {
            mixes.push(item);
        }
    }
    let mut smart = Vec::new();
    for s in smart_visible(person)? {
        let (count, cov) = match evaluate(&s, now)? {
            Ok(ids) => (ids.len(), with_lib(|lib| covers(lib, &ids))?),
            Err(_) => (0, vec![]),
        };
        smart.push(json!({ "id": format!("smart-{}", s.id), "title": s.name, "subtitle": format!("Smart playlist · {count} tracks"), "kind": "smart", "covers": cov, "count": count }));
    }
    let mut radio = Vec::new();
    // radio from what you played last
    if let Ok(r) = db::query(&format!("SELECT track_id FROM hearth.plays WHERE track_id IS NOT NULL AND kind = 'library'{} ORDER BY started DESC LIMIT 1", person_filter(person)), &[]) {
        if let Some(t) = r.rows.first().and_then(|x| x[0].as_i64()) {
            if let Some((title, album)) = with_lib(|lib| lib.by_id.get(&t).map(|&i| (lib.tracks[i].title.clone(), lib.tracks[i].album_id)))? {
                radio.push(json!({ "id": format!("radio-track-{t}"), "title": format!("Radio: {title}"), "subtitle": "More like what you played last", "kind": "radio", "covers": [album] }));
            }
        }
    }
    let mut rows = Vec::new();
    if !mixes.is_empty() {
        rows.push(json!({ "id": "mixes", "title": "Your mixes", "items": mixes }));
    }
    if !moods.is_empty() {
        rows.push(json!({ "id": "moods", "title": "Moods", "items": moods }));
    }
    if !smart.is_empty() {
        rows.push(json!({ "id": "smart", "title": "Smart playlists", "items": smart }));
    }
    if !radio.is_empty() {
        rows.push(json!({ "id": "radio", "title": "Radio", "items": radio }));
    }
    Ok(json!({ "rows": rows }))
}

fn item_tracks(person: i64, item: &str, now: i64) -> Result<Option<Value>, Error> {
    if let Some(key) = item.strip_prefix("mix-") {
        ensure_mixes(person, now)?;
        let r = db::query("SELECT tracks FROM mixes WHERE person = ?1 AND key = ?2", &[json!(person), json!(key)])?;
        return Ok(r.rows.first().map(|x| json!({ "tracks": parse_ids(&x[0]) })));
    }
    if let Some(id) = item.strip_prefix("smart-").and_then(|x| x.parse::<i64>().ok()) {
        let Some(s) = smart_get(id)? else { return Ok(None) };
        if s.owner != person && !s.shared {
            return Ok(None);
        }
        return Ok(Some(match evaluate(&s, now)? {
            Ok(ids) => json!({ "tracks": ids }),
            Err(e) => json!({ "tracks": [], "error": e }),
        }));
    }
    if let Some(rest) = item.strip_prefix("radio-") {
        let (kind, id) = rest.split_once('-').unwrap_or(("track", rest));
        let Ok(id) = id.parse::<i64>() else { return Ok(None) };
        let seed = json!({ "kind": kind, "id": id });
        let n = setting_num("radio_batch", 10.0).clamp(3.0, 30.0) as usize;
        let mut first = with_lib(|lib| if kind == "track" { seed_tracks(lib, kind, id) } else { vec![] })?;
        first.extend(radio_pick(&seed, &first.clone(), &[], &[], n, now as u64)?);
        return Ok(Some(json!({ "tracks": first, "radio": seed })));
    }
    Ok(None)
}

// ---------- routes ----------

fn may_steer(req: &Request) -> bool {
    matches!(req.role.as_str(), "admin" | "user")
}

#[plugin_fn]
pub fn http(input: String) -> FnResult<String> {
    let req = Request::parse(&input)?;
    let person = person_of(&req);
    let now = now_ms();
    let path = req.path.trim_end_matches('/').to_string();
    let parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
    let m = req.method.as_str();
    Ok(match (m, parts.as_slice()) {
        ("GET", ["foryou"]) => respond(200, &foryou_rows(person, now)?),
        ("GET", ["foryou", item, "tracks"]) => match item_tracks(person, item, now)? {
            Some(v) => respond(200, &v),
            None => err(404, "no such item"),
        },
        ("POST", ["refresh"]) => respond(200, &json!({ "mixes": store_mixes(person, now)? })),
        ("GET", ["smart"]) => respond(200, &json!(smart_visible(person)?.iter().map(|s| smart_json(s, person)).collect::<Vec<_>>())),
        ("POST", ["smart", "preview"]) => {
            let s = match smart_from(&req.json(), person) {
                Ok(s) => s,
                Err(e) => return Ok(err(400, &e)),
            };
            match evaluate(&s, now)? {
                Ok(ids) => {
                    let sample = with_lib(|lib| {
                        ids.iter().take(20).filter_map(|t| lib.by_id.get(t).map(|&i| json!({ "id": t, "title": lib.tracks[i].title, "artist": lib.tracks[i].artist }))).collect::<Vec<_>>()
                    })?;
                    respond(200, &json!({ "count": ids.len(), "tracks": sample }))
                }
                Err(e) => respond(200, &json!({ "count": 0, "tracks": [], "error": e })),
            }
        }
        ("POST", ["smart"]) => {
            if req.user_id().is_none() && req.role != "admin" {
                return Ok(err(403, "log in to make smart playlists"));
            }
            let s = match smart_from(&req.json(), person) {
                Ok(s) => s,
                Err(e) => return Ok(err(400, &e)),
            };
            if let Err(e) = evaluate(&s, now)? {
                return Ok(err(400, &format!("the search: {e}")));
            }
            let (_, id) = db::exec(
                "INSERT INTO smartlists(owner, name, query, sort, limit_count, limit_minutes, shared, created, updated) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?8)",
                &[json!(person), json!(s.name), json!(s.query), json!(s.sort), json!(s.limit_count), json!(s.limit_minutes), json!(s.shared as i64), json!(now)],
            )?;
            respond(201, &smart_json(&Smart { id, ..s }, person))
        }
        (_, ["smart", id, rest @ ..]) => {
            let Ok(id) = id.parse::<i64>() else { return Ok(err(404, "no such smart playlist")) };
            let Some(cur) = smart_get(id)? else { return Ok(err(404, "no such smart playlist")) };
            if cur.owner != person && !cur.shared {
                return Ok(err(404, "no such smart playlist"));
            }
            match (m, rest) {
                ("GET", []) => respond(200, &smart_json(&cur, person)),
                ("GET", ["tracks"]) => match evaluate(&cur, now)? {
                    Ok(ids) => respond(200, &json!({ "tracks": ids })),
                    Err(e) => respond(200, &json!({ "tracks": [], "error": e })),
                },
                ("PUT", []) | ("DELETE", []) if cur.owner != person && req.role != "admin" => err(403, "only its owner changes it"),
                ("PUT", []) => {
                    let s = match smart_from(&req.json(), cur.owner) {
                        Ok(s) => s,
                        Err(e) => return Ok(err(400, &e)),
                    };
                    if let Err(e) = evaluate(&s, now)? {
                        return Ok(err(400, &format!("the search: {e}")));
                    }
                    db::exec(
                        "UPDATE smartlists SET name = ?2, query = ?3, sort = ?4, limit_count = ?5, limit_minutes = ?6, shared = ?7, updated = ?8 WHERE id = ?1",
                        &[json!(id), json!(s.name), json!(s.query), json!(s.sort), json!(s.limit_count), json!(s.limit_minutes), json!(s.shared as i64), json!(now)],
                    )?;
                    respond(200, &smart_json(&Smart { id, owner: cur.owner, ..s }, person))
                }
                ("DELETE", []) => {
                    db::exec("DELETE FROM smartlists WHERE id = ?1", &[json!(id)])?;
                    respond(200, &json!({ "ok": true }))
                }
                _ => err(404, "no such route"),
            }
        }
        ("GET", ["radio", "seed"]) => {
            let kind = req.param("kind").unwrap_or_else(|| "track".into());
            if !matches!(kind.as_str(), "track" | "album" | "artist") {
                return Ok(err(400, "kind: track, album or artist"));
            }
            let Some(id) = req.param("id").and_then(|x| x.parse::<i64>().ok()) else { return Ok(err(400, "id: a number")) };
            match item_tracks(person, &format!("radio-{kind}-{id}"), now)? {
                Some(v) if v["tracks"].as_array().is_some_and(|a| !a.is_empty()) => respond(200, &v),
                _ => err(404, "nothing like that in the library"),
            }
        }
        ("POST", ["radio", "follow"]) => {
            if !may_steer(&req) {
                return Ok(err(403, "only users keep a radio going"));
            }
            let b = req.json();
            let Some(zone) = b["zone"].as_str() else { return Ok(err(400, "zone")) };
            let seed = b["seed"].clone();
            if !seed.is_object() {
                return Ok(err(400, "seed"));
            }
            let tracks = parse_ids(&b["tracks"]);
            db::exec(
                "INSERT INTO radios(zone, person, seed, recent, started) VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(zone) DO UPDATE SET person = excluded.person, seed = excluded.seed, recent = excluded.recent, liked = '[]', disliked = '[]', started = excluded.started",
                &[json!(zone), json!(person), json!(seed.to_string()), json!(ids_json(&tracks)), json!(now)],
            )?;
            respond(200, &json!({ "ok": true, "zone": zone }))
        }
        ("POST", ["radio", "stop"]) => {
            let b = req.json();
            let Some(zone) = b["zone"].as_str() else { return Ok(err(400, "zone")) };
            db::exec("DELETE FROM radios WHERE zone = ?1", &[json!(zone)])?;
            respond(200, &json!({ "ok": true }))
        }
        ("POST", ["radio", "steer"]) => {
            if !may_steer(&req) {
                return Ok(err(403, "only users steer a radio"));
            }
            let b = req.json();
            let (Some(zone), Some(track)) = (b["zone"].as_str(), b["track"].as_i64()) else { return Ok(err(400, "zone and track")) };
            let Some((_, _, liked, disliked, _)) = radio_get(zone)? else { return Ok(err(404, "no radio in this zone")) };
            let more = b["more"].as_bool().unwrap_or(true);
            let (mut l, mut d) = (liked, disliked);
            l.retain(|x| *x != track);
            d.retain(|x| *x != track);
            if more {
                l.push(track);
            } else {
                d.push(track);
            }
            db::exec("UPDATE radios SET liked = ?2, disliked = ?3 WHERE zone = ?1", &[json!(zone), json!(ids_json(&keep_last(l, 50))), json!(ids_json(&keep_last(d, 50)))])?;
            respond(200, &json!({ "ok": true }))
        }
        ("GET", ["radio", zone]) => match radio_get(zone)? {
            Some((seed, recent, liked, disliked, _)) => respond(200, &json!({ "active": true, "seed": seed, "played": recent.len(), "liked": liked, "disliked": disliked })),
            None => respond(200, &json!({ "active": false })),
        },
        _ => err(404, "no such route"),
    })
}

// ---------- events and the nightly mixes ----------

#[plugin_fn]
pub fn init(_: String) -> FnResult<()> {
    cron("nightly", "0 4 * * *")?;
    info("Mixes ready");
    Ok(())
}

#[plugin_fn]
pub fn tick(name: String) -> FnResult<()> {
    if name == "nightly" {
        let now = now_ms();
        forget_library();
        for p in persons() {
            if let Err(e) = store_mixes(p, now) {
                warn(&format!("mixes for {p}: {e}"));
            }
        }
    }
    Ok(())
}

#[plugin_fn]
pub fn on_event(input: String) -> FnResult<()> {
    match event(&input)? {
        Event::ZoneChanged { zone } => {
            if let Err(e) = top_up(&zone) {
                warn(&format!("radio: {e}"));
            }
        }
        Event::ScanFinished { .. } => forget_library(),
        Event::PlayEnded { play } => {
            // a skip early in a radio track steers the radio away from it
            if let (Some(z), Some(t)) = (play.zone_id.as_deref(), play.track_id) {
                let heard = play.heard_ms.unwrap_or(0);
                if play.counted == Some(false) && heard < 30_000 && heard * 2 < play.duration_ms.unwrap_or(i64::MAX) {
                    if let Some((_, recent, liked, disliked, _)) = radio_get(z)? {
                        if recent.contains(&t) && !disliked.contains(&t) && !liked.contains(&t) {
                            let mut d = disliked;
                            d.push(t);
                            db::exec("UPDATE radios SET disliked = ?2 WHERE zone = ?1", &[json!(z), json!(ids_json(&keep_last(d, 50)))])?;
                        }
                    }
                }
            }
        }
        _ => {}
    }
    Ok(())
}
