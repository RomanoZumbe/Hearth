//! Advanced search: a small query language compiled to SQL over the library.
//!
//! ```text
//! pink floyd                     words: each must appear in title, artist or album
//! artist:"miles davis"           field conditions (quotes for spaces)
//! genre:jazz mood:calm           tag categories by name; tag: matches any category
//! year:1970..1979  year:>=2000   comparisons and ranges (also rate, bits, duration)
//! rate:>48k  bits:24  duration:>8m  format:flac  is:fav  is:hires  playlist:mix
//! origin:recording  origin:rip  origin:files   how it came into the library
//! bpm:120..128  energy:>0.7  dance:>60%  key:"A minor"  key:Am  camelot:8A   sound features
//! mood:calm  mood:party        moods from the sound (and a "mood" tag category if you have one)
//! genre:rock OR genre:metal      AND is implied; OR, NOT / -term, parentheses
//! -tag:christmas  NOT (mood:sad OR mood:dark)
//! tag:*jazz*                     * is a wildcard in tag names and text
//! ```
//!
//! Conditions are evaluated per track. A track carries a tag when it or (for tags set by
//! hand) its album does. Albums and artists in the results are those of matching tracks;
//! playlists match when the query only uses tags and words (playlist tags, playlist names).

use std::fmt::Write as _;

use anyhow::{Result, bail};
use rusqlite::types::Value as SqlValue;
use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Op {
    Contains,
    Eq,
    Gt,
    Ge,
    Lt,
    Le,
    Range,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Node {
    And(Vec<Node>),
    Or(Vec<Node>),
    Not(Box<Node>),
    /// `field` is "" for bare words.
    Cond {
        field: String,
        op: Op,
        value: String,
    },
}

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    LParen,
    RParen,
    And,
    Or,
    Not,
    Term { field: String, op: Op, value: String },
}

/// Parse error with the character position it refers to.
#[derive(Debug, Serialize)]
pub struct ParseError {
    pub message: String,
    pub at: usize,
}

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} (at {})", self.message, self.at)
    }
}

fn tokenize(q: &str) -> Result<Vec<(Tok, usize)>, ParseError> {
    let chars: Vec<char> = q.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    let read_quoted = |i: &mut usize| -> Result<String, ParseError> {
        let start = *i;
        *i += 1;
        let mut s = String::new();
        while *i < chars.len() && chars[*i] != '"' {
            if chars[*i] == '\\' && *i + 1 < chars.len() {
                *i += 1;
            }
            s.push(chars[*i]);
            *i += 1;
        }
        if *i >= chars.len() {
            return Err(ParseError { message: "missing closing quote".into(), at: start });
        }
        *i += 1;
        Ok(s)
    };
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        let at = i;
        match c {
            '(' => {
                out.push((Tok::LParen, at));
                i += 1;
                continue;
            }
            ')' => {
                out.push((Tok::RParen, at));
                i += 1;
                continue;
            }
            '|' => {
                out.push((Tok::Or, at));
                i += if chars.get(i + 1) == Some(&'|') { 2 } else { 1 };
                continue;
            }
            '-' | '!' if chars.get(i + 1).is_some_and(|n| !n.is_whitespace() && *n != ')') => {
                out.push((Tok::Not, at));
                i += 1;
                continue;
            }
            _ => {}
        }
        // A term: [field:][op]value, value possibly quoted.
        let mut field = String::new();
        let mut value;
        if c == '"' {
            value = read_quoted(&mut i)?;
            out.push((Tok::Term { field, op: Op::Contains, value }, at));
            continue;
        }
        let mut word = String::new();
        while i < chars.len() && !chars[i].is_whitespace() && !matches!(chars[i], '(' | ')' | ':' | '"') {
            word.push(chars[i]);
            i += 1;
        }
        if i < chars.len() && chars[i] == ':' && !word.is_empty() {
            field = word.to_lowercase();
            i += 1;
            let mut op = Op::Contains;
            for (sym, o) in [(">=", Op::Ge), ("<=", Op::Le), (">", Op::Gt), ("<", Op::Lt), ("=", Op::Eq)] {
                let s: Vec<char> = sym.chars().collect();
                if chars[i..].starts_with(&s) {
                    op = o;
                    i += s.len();
                    break;
                }
            }
            if i < chars.len() && chars[i] == '"' {
                value = read_quoted(&mut i)?;
            } else {
                value = String::new();
                while i < chars.len() && !chars[i].is_whitespace() && !matches!(chars[i], '(' | ')') {
                    value.push(chars[i]);
                    i += 1;
                }
            }
            if value.is_empty() {
                return Err(ParseError { message: format!("“{field}:” needs a value"), at });
            }
            if op == Op::Contains && value.contains("..") {
                op = Op::Range;
            }
            out.push((Tok::Term { field, op, value }, at));
            continue;
        }
        if word.is_empty() {
            // A stray ':' or similar.
            i += 1;
            continue;
        }
        match word.as_str() {
            "AND" | "&&" => out.push((Tok::And, at)),
            "OR" => out.push((Tok::Or, at)),
            "NOT" => out.push((Tok::Not, at)),
            _ => out.push((Tok::Term { field, op: Op::Contains, value: word }, at)),
        }
    }
    Ok(out)
}

struct Parser {
    toks: Vec<(Tok, usize)>,
    pos: usize,
    len: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.pos).map(|t| &t.0)
    }
    fn at(&self) -> usize {
        self.toks.get(self.pos).map(|t| t.1).unwrap_or(self.len)
    }
    fn or(&mut self) -> Result<Node, ParseError> {
        let mut parts = vec![self.and()?];
        while self.peek() == Some(&Tok::Or) {
            self.pos += 1;
            parts.push(self.and()?);
        }
        Ok(if parts.len() == 1 { parts.pop().unwrap() } else { Node::Or(parts) })
    }
    fn and(&mut self) -> Result<Node, ParseError> {
        let mut parts = vec![self.unary()?];
        loop {
            match self.peek() {
                Some(Tok::And) => {
                    self.pos += 1;
                    parts.push(self.unary()?);
                }
                Some(Tok::Term { .. } | Tok::Not | Tok::LParen) => parts.push(self.unary()?),
                _ => break,
            }
        }
        Ok(if parts.len() == 1 { parts.pop().unwrap() } else { Node::And(parts) })
    }
    fn unary(&mut self) -> Result<Node, ParseError> {
        let at = self.at();
        match self.toks.get(self.pos).map(|t| t.0.clone()) {
            Some(Tok::Not) => {
                self.pos += 1;
                Ok(Node::Not(Box::new(self.unary()?)))
            }
            Some(Tok::LParen) => {
                self.pos += 1;
                let n = self.or()?;
                if self.peek() != Some(&Tok::RParen) {
                    return Err(ParseError { message: "missing “)”".into(), at });
                }
                self.pos += 1;
                Ok(n)
            }
            Some(Tok::Term { field, op, value }) => {
                self.pos += 1;
                Ok(Node::Cond { field, op, value })
            }
            Some(Tok::RParen) => Err(ParseError { message: "unexpected “)”".into(), at }),
            Some(Tok::And | Tok::Or) => Err(ParseError { message: "AND/OR needs something on both sides".into(), at }),
            None => Err(ParseError { message: "the query ends too early".into(), at }),
        }
    }
}

pub fn parse(q: &str) -> Result<Option<Node>, ParseError> {
    let toks = tokenize(q)?;
    if toks.is_empty() {
        return Ok(None);
    }
    let mut p = Parser { toks, pos: 0, len: q.chars().count() };
    let n = p.or()?;
    if p.pos < p.toks.len() {
        return Err(ParseError { message: "unexpected “)”".into(), at: p.at() });
    }
    Ok(Some(n))
}

/// True for a query of plain words only (no fields or operators).
pub fn is_plain(n: &Node) -> bool {
    match n {
        Node::Cond { field, op: Op::Contains, .. } => field.is_empty(),
        Node::And(v) => v.iter().all(is_plain),
        _ => false,
    }
}

// ---------- compiling ----------

/// What a query is compiled against.
#[derive(Clone, Copy, PartialEq)]
pub enum Target {
    /// `tracks t JOIN albums al JOIN artists ar`
    Track,
    /// `playlists p`
    Playlist,
}

pub struct Ctx {
    /// (normalized name, id) of tag categories.
    pub categories: Vec<(String, i64)>,
    /// Whose favourites "is:fav" means (0: the household's).
    pub fav_user: i64,
}

pub fn norm_field(s: &str) -> String {
    s.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect()
}

fn like(v: &str, contains: bool) -> String {
    let esc = v.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_").replace('*', "%");
    if contains && !v.contains('*') { format!("%{esc}%") } else { esc }
}

pub const FIELDS: &[&str] = &["title", "artist", "album", "tag", "year", "format", "rate", "bits", "duration", "is", "playlist", "path", "origin", "bpm", "energy", "dance", "key", "camelot", "mood"];

/// Parse a number with an optional unit: "96k" → 96000, "8m" (duration) → 480000 ms, "90s".
fn number(field: &str, v: &str) -> Result<f64> {
    let v = v.trim().to_lowercase();
    let (num, mult) = match field {
        "rate" => match v.strip_suffix("khz").or_else(|| v.strip_suffix('k')) {
            Some(n) => (n.to_string(), 1000.0),
            None => (v.strip_suffix("hz").unwrap_or(&v).to_string(), 1.0),
        },
        "duration" => {
            if let Some((m, s)) = v.split_once(':') {
                let m: f64 = m.parse().map_err(|_| anyhow::anyhow!("“{v}” isn't a duration"))?;
                let s: f64 = s.parse().map_err(|_| anyhow::anyhow!("“{v}” isn't a duration"))?;
                return Ok((m * 60.0 + s) * 1000.0);
            }
            match v.strip_suffix("min").or_else(|| v.strip_suffix('m')) {
                Some(n) => (n.to_string(), 60_000.0),
                None => (v.strip_suffix('s').unwrap_or(&v).to_string(), 1000.0),
            }
        }
        // 0–1, or a percentage: "0.7", "70%", "70"
        "energy" | "dance" => {
            let n: f64 = v.trim_end_matches('%').parse().map_err(|_| anyhow::anyhow!("“{v}” isn't a number for {field} (0–1 or a percentage)"))?;
            return Ok(if n > 1.0 { n / 100.0 } else { n });
        }
        _ => (v.clone(), 1.0),
    };
    let n: f64 = num.parse().map_err(|_| anyhow::anyhow!("“{v}” isn't a number for {field}"))?;
    Ok(n * mult)
}

fn compare(col: &str, field: &str, op: &Op, value: &str, params: &mut Vec<SqlValue>) -> Result<String> {
    let one = |v: &str, params: &mut Vec<SqlValue>| -> Result<()> {
        params.push(SqlValue::Real(number(field, v)?));
        Ok(())
    };
    Ok(match op {
        Op::Range => {
            let (a, b) = value.split_once("..").unwrap_or((value, ""));
            match (a.is_empty(), b.is_empty()) {
                (false, false) => {
                    one(a, params)?;
                    one(b, params)?;
                    format!("({col} BETWEEN ? AND ?)")
                }
                (false, true) => {
                    one(a, params)?;
                    format!("({col} >= ?)")
                }
                (true, false) => {
                    one(b, params)?;
                    format!("({col} <= ?)")
                }
                _ => bail!("a range needs a start or an end"),
            }
        }
        _ => {
            one(value, params)?;
            let sym = match op {
                Op::Gt => ">",
                Op::Ge => ">=",
                Op::Lt => "<",
                Op::Le => "<=",
                _ => "=",
            };
            format!("({col} {sym} ?)")
        }
    })
}

/// Codec names as stored by the scanner for the formats people type.
fn codec_values(v: &str) -> Vec<&'static str> {
    match v.to_lowercase().as_str() {
        "flac" => vec!["Flac"],
        "mp3" | "mpeg" => vec!["Mpeg"],
        "aac" | "m4a" | "mp4" | "alac" => vec!["Mp4", "Aac"],
        "ogg" | "vorbis" => vec!["Vorbis"],
        "opus" => vec!["Opus"],
        "wav" | "wave" => vec!["Wav"],
        "aiff" | "aif" => vec!["Aiff"],
        "wavpack" | "wv" => vec!["WavPack"],
        "ape" => vec!["Ape"],
        _ => vec![],
    }
}

impl Ctx {
    fn category(&self, field: &str) -> Option<i64> {
        let f = norm_field(field);
        self.categories.iter().find(|(n, _)| *n == f).map(|(_, id)| *id)
    }

    /// Resolve a field name: built-in field, or a tag category ("cat:<id>").
    fn field(&self, f: &str) -> Result<String> {
        let canonical = match f {
            "" => "",
            "title" | "t" | "name" | "song" => "title",
            "artist" | "a" | "by" => "artist",
            "album" | "al" => "album",
            "tag" | "tags" => "tag",
            "year" | "y" | "date" => "year",
            "format" | "codec" | "type" => "format",
            "rate" | "samplerate" | "sr" | "khz" => "rate",
            "bits" | "bitdepth" | "depth" => "bits",
            "duration" | "length" | "len" | "time" => "duration",
            "is" | "has" => "is",
            "playlist" | "pl" => "playlist",
            "path" | "file" | "folder" => "path",
            "origin" | "from" | "source" => "origin",
            "bpm" | "tempo" => "bpm",
            "energy" => "energy",
            "dance" | "danceability" => "dance",
            "key" => "key",
            "camelot" => "camelot",
            "mood" | "moods" => "mood",
            other => {
                if let Some(id) = self.category(other) {
                    return Ok(format!("cat:{id}"));
                }
                bail!("unknown field “{other}:”; use one of {}, or a tag category", FIELDS.join(", "))
            }
        };
        Ok(canonical.to_string())
    }

    pub fn compile(&self, n: &Node, target: Target, params: &mut Vec<SqlValue>) -> Result<String> {
        Ok(match n {
            Node::And(v) | Node::Or(v) => {
                let sep = if matches!(n, Node::And(_)) { " AND " } else { " OR " };
                let parts: Vec<String> = v.iter().map(|x| self.compile(x, target, params)).collect::<Result<_>>()?;
                format!("({})", parts.join(sep))
            }
            Node::Not(x) => format!("(NOT {})", self.compile(x, target, params)?),
            Node::Cond { field, op, value } => self.cond(&self.field(field)?, op, value, target, params)?,
        })
    }

    fn tag_cond(&self, category: Option<i64>, op: &Op, value: &str, target: Target, params: &mut Vec<SqlValue>) -> String {
        let mut m = String::from("g.name LIKE ? ESCAPE '\\'");
        // Tag names match whole (case-insensitive) unless wildcards are used; `~` = contains.
        let contains = value.starts_with('~');
        let v = value.trim_start_matches('~');
        if let Some(c) = category {
            let _ = write!(m, " AND g.category_id = {c}");
        }
        let _ = op;
        let pat = like(v, contains);
        match target {
            Target::Track => {
                params.push(SqlValue::Text(pat.clone()));
                params.push(SqlValue::Text(pat));
                format!(
                    "(t.id IN (SELECT e.track_id FROM track_tags_eff e JOIN tags g ON g.id = e.tag_id WHERE {m})
                      OR t.album_id IN (SELECT e.album_id FROM album_tags_eff e JOIN tags g ON g.id = e.tag_id WHERE e.auto = 0 AND {m}))"
                )
            }
            Target::Playlist => {
                params.push(SqlValue::Text(pat));
                format!("(CAST(p.id AS TEXT) IN (SELECT l.key FROM tag_links l JOIN tags g ON g.id = l.tag_id WHERE l.kind = 'playlist' AND {m}))")
            }
        }
    }

    fn text(&self, cols: &[&str], op: &Op, value: &str, params: &mut Vec<SqlValue>) -> String {
        let (sql_op, pat) = if *op == Op::Eq { ("LIKE", like(value, false)) } else { ("LIKE", like(value, true)) };
        let parts: Vec<String> = cols
            .iter()
            .map(|c| {
                params.push(SqlValue::Text(pat.clone()));
                format!("{c} {sql_op} ? ESCAPE '\\'")
            })
            .collect();
        format!("({})", parts.join(" OR "))
    }

    fn cond(&self, field: &str, op: &Op, value: &str, target: Target, params: &mut Vec<SqlValue>) -> Result<String> {
        if let Some(id) = field.strip_prefix("cat:") {
            return Ok(self.tag_cond(Some(id.parse()?), op, value, target, params));
        }
        if target == Target::Playlist {
            return match field {
                "tag" => Ok(self.tag_cond(None, op, value, target, params)),
                // playlists have no sound: `mood:` means the "Mood" tag category there
                "mood" => match self.category("mood") {
                    Some(id) => Ok(self.tag_cond(Some(id), op, value, target, params)),
                    None => bail!("not a playlist condition"),
                },
                "" | "title" | "playlist" => Ok(self.text(&["p.name"], op, value, params)),
                _ => bail!("not a playlist condition"),
            };
        }
        let numeric = matches!(op, Op::Gt | Op::Ge | Op::Lt | Op::Le | Op::Range);
        Ok(match field {
            "" => self.text(&["t.title", "t.artist", "al.title", "ar.name"], op, value, params),
            "title" => self.text(&["t.title"], op, value, params),
            "artist" => self.text(&["t.artist", "ar.name"], op, value, params),
            "album" => self.text(&["al.title"], op, value, params),
            "path" => self.text(&["t.path"], op, value, params),
            "tag" => self.tag_cond(None, op, value, target, params),
            "year" => compare("al.year", "year", if numeric { op } else { &Op::Eq }, value, params)?,
            "rate" => compare("t.sample_rate", "rate", if numeric { op } else { &Op::Eq }, value, params)?,
            "bits" => compare("t.bit_depth", "bits", if numeric { op } else { &Op::Eq }, value, params)?,
            // "duration:8m" without a comparison means at least that long.
            "duration" => compare("t.duration_ms", "duration", if numeric { op } else { &Op::Ge }, value, params)?,
            "format" => {
                let codecs = codec_values(value);
                if codecs.is_empty() {
                    bail!("unknown format “{value}” (flac, mp3, aac, alac, ogg, opus, wav, aiff, wavpack, ape)");
                }
                let qs: Vec<String> = codecs
                    .iter()
                    .map(|c| {
                        params.push(SqlValue::Text(c.to_string()));
                        "?".to_string()
                    })
                    .collect();
                format!("(t.codec IN ({}))", qs.join(", "))
            }
            // how it came into the library (recording, rip, files: added outside Hearth)
            "origin" => match value.to_lowercase().as_str() {
                v @ ("recording" | "recorded" | "rip" | "ripped" | "cd" | "import") => {
                    let kind = match v {
                        "recorded" => "recording",
                        "ripped" | "cd" => "rip",
                        k => k,
                    };
                    params.push(SqlValue::Text(kind.to_string()));
                    "(t.path IN (SELECT path FROM origins WHERE kind = ?))".to_string()
                }
                "files" | "outside" => "(t.path NOT IN (SELECT path FROM origins))".to_string(),
                other => bail!("unknown “origin:{other}” (recording, rip, files)"),
            },
            // sound features (analysis version 3)
            "bpm" => {
                let cond = if numeric {
                    compare("bpm", "bpm", op, value, params)?
                } else {
                    // "bpm:120": within 3 BPM
                    let v = number("bpm", value)?;
                    params.push(SqlValue::Real(v - 3.0));
                    params.push(SqlValue::Real(v + 3.0));
                    "(bpm BETWEEN ? AND ?)".to_string()
                };
                format!("(t.path IN (SELECT path FROM track_analysis WHERE status = 'ok' AND {cond}))")
            }
            f @ ("energy" | "dance") => {
                let col = if f == "energy" { "energy" } else { "danceability" };
                // "energy:0.7" without a comparison means at least that much
                let cond = compare(col, f, if numeric { op } else { &Op::Ge }, value, params)?;
                format!("(t.path IN (SELECT path FROM track_analysis WHERE status = 'ok' AND {cond}))")
            }
            "key" | "camelot" => {
                let Some(k) = crate::features::Key::parse(value) else {
                    bail!("unknown key “{value}” (for example A minor, Am, C#, Db major, 8A)");
                };
                params.push(SqlValue::Text(k.camelot()));
                "(t.path IN (SELECT path FROM track_analysis WHERE status = 'ok' AND camelot = ?))".to_string()
            }
            "mood" => {
                let v = value.to_lowercase();
                let sound = super::moods::MOODS.contains(&v.as_str());
                let tags = self.category("mood");
                let mut parts = Vec::new();
                if sound {
                    params.push(SqlValue::Text(format!("%,{v},%")));
                    parts.push("(t.path IN (SELECT path FROM track_analysis WHERE status = 'ok' AND moods LIKE ?))".to_string());
                }
                if let Some(id) = tags {
                    parts.push(self.tag_cond(Some(id), op, value, target, params));
                }
                if parts.is_empty() {
                    bail!("unknown mood “{value}” ({})", super::moods::MOODS.join(", "));
                }
                format!("({})", parts.join(" OR "))
            }
            "playlist" => {
                params.push(SqlValue::Text(like(value, !value.contains('*'))));
                "(t.id IN (SELECT t2.id FROM playlist_tracks pt JOIN playlists p ON p.id = pt.playlist_id
                    JOIN tracks t2 ON t2.id = pt.track_id OR (pt.track_id IS NULL AND t2.path = pt.path)
                    WHERE p.name LIKE ? ESCAPE '\\'))"
                    .to_string()
            }
            "is" => match value.to_lowercase().as_str() {
                "fav" | "favourite" | "favorite" | "liked" => {
                    params.push(SqlValue::Integer(self.fav_user));
                    params.push(SqlValue::Integer(self.fav_user));
                    "(t.path IN (SELECT key FROM favorites WHERE kind = 'track' AND user_id = ?)
                    OR lower(trim(ar.name)) || char(31) || lower(trim(al.title)) IN (SELECT key FROM favorites WHERE kind = 'album' AND user_id = ?))"
                        .to_string()
                }
                "hires" | "hi-res" => "(t.bit_depth > 16 OR t.sample_rate > 48000)".to_string(),
                "lossless" => "(t.codec IN ('Flac', 'Wav', 'Aiff', 'WavPack', 'Ape') OR (t.codec = 'Mp4' AND t.bit_depth IS NOT NULL))".to_string(),
                "lossy" => "(t.codec IN ('Mpeg', 'Vorbis', 'Opus', 'Aac') OR (t.codec = 'Mp4' AND t.bit_depth IS NULL))".to_string(),
                "tagged" => "(t.id IN (SELECT track_id FROM track_tags_eff) OR t.album_id IN (SELECT album_id FROM album_tags_eff))".to_string(),
                "untagged" => "(t.id NOT IN (SELECT track_id FROM track_tags_eff) AND t.album_id NOT IN (SELECT album_id FROM album_tags_eff))".to_string(),
                other => bail!("unknown “is:{other}” (fav, hires, lossless, lossy, tagged, untagged)"),
            },
            other => bail!("unknown field {other}"),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(field: &str, op: Op, value: &str) -> Node {
        Node::Cond { field: field.into(), op, value: value.into() }
    }

    #[test]
    fn parses() {
        assert_eq!(parse("").unwrap(), None);
        assert_eq!(parse("pink floyd").unwrap().unwrap(), Node::And(vec![c("", Op::Contains, "pink"), c("", Op::Contains, "floyd")]));
        assert_eq!(parse(r#"artist:"miles davis""#).unwrap().unwrap(), c("artist", Op::Contains, "miles davis"));
        assert_eq!(parse("year:1970..1979").unwrap().unwrap(), c("year", Op::Range, "1970..1979"));
        assert_eq!(parse("rate:>=96k").unwrap().unwrap(), c("rate", Op::Ge, "96k"));
        assert_eq!(
            parse("genre:rock OR genre:metal -mood:sad").unwrap().unwrap(),
            Node::Or(vec![c("genre", Op::Contains, "rock"), Node::And(vec![c("genre", Op::Contains, "metal"), Node::Not(Box::new(c("mood", Op::Contains, "sad")))])])
        );
        assert_eq!(parse("(a OR b) NOT c").unwrap().unwrap(), Node::And(vec![Node::Or(vec![c("", Op::Contains, "a"), c("", Op::Contains, "b")]), Node::Not(Box::new(c("", Op::Contains, "c")))]));
        // lowercase "and"/"or" are words (song titles), a lone "-" is a word too
        assert_eq!(parse("rock and roll").unwrap().unwrap(), Node::And(vec![c("", Op::Contains, "rock"), c("", Op::Contains, "and"), c("", Op::Contains, "roll")]));
        assert_eq!(parse("AC/DC - live").unwrap().unwrap(), Node::And(vec![c("", Op::Contains, "AC/DC"), c("", Op::Contains, "-"), c("", Op::Contains, "live")]));
        assert!(is_plain(&parse("pink floyd").unwrap().unwrap()));
        assert!(!is_plain(&parse("artist:x").unwrap().unwrap()));
    }

    #[test]
    fn errors() {
        assert!(parse(r#"artist:"open"#).unwrap_err().message.contains("quote"));
        assert!(parse("(a OR b").unwrap_err().message.contains(")"));
        assert!(parse("a OR").unwrap_err().message.contains("early"));
        assert!(parse("year:").unwrap_err().message.contains("needs a value"));
        assert!(parse("a)").is_err());
        let ctx = Ctx { categories: vec![("genre".into(), 1)], fav_user: 0 };
        let mut p = Vec::new();
        assert!(ctx.compile(&parse("colour:red").unwrap().unwrap(), Target::Track, &mut p).unwrap_err().to_string().contains("unknown field"));
        assert!(ctx.compile(&parse("year:abc").unwrap().unwrap(), Target::Track, &mut p).is_err());
        assert!(ctx.compile(&parse("format:xyz").unwrap().unwrap(), Target::Track, &mut p).is_err());
    }

    #[test]
    fn numbers() {
        assert_eq!(number("rate", "96k").unwrap(), 96000.0);
        assert_eq!(number("rate", "44.1khz").unwrap(), 44100.0);
        assert_eq!(number("duration", "8m").unwrap(), 480_000.0);
        assert_eq!(number("energy", "70%").unwrap(), 0.7);
        assert_eq!(number("energy", "0.7").unwrap(), 0.7);
        assert_eq!(number("dance", "65").unwrap(), 0.65);
        assert_eq!(number("bpm", "128").unwrap(), 128.0);
        assert_eq!(number("duration", "1:30").unwrap(), 90_000.0);
        assert_eq!(number("duration", "90s").unwrap(), 90_000.0);
    }
}

// ---------- running ----------

use super::collections::Playlist;
use super::{ALBUM_SELECT, Album, Artist, Library, TRACK_SELECT, Track, row_album, row_track};

#[derive(Debug, Serialize)]
pub struct QueryResult {
    pub tracks: Vec<Track>,
    pub albums: Vec<Album>,
    pub artists: Vec<Artist>,
    pub playlists: Vec<Playlist>,
    pub total_tracks: i64,
    pub total_albums: i64,
    /// Plain words only (simple search).
    pub plain: bool,
    /// The parsed query, for the filter builder.
    pub ast: Option<Node>,
}

const FROM: &str = "FROM tracks t JOIN albums al ON al.id = t.album_id JOIN artists ar ON ar.id = al.artist_id";

impl Library {
    fn query_ctx(&self) -> Result<Ctx> {
        let c = self.conn.lock();
        let mut st = c.prepare("SELECT name, id FROM tag_categories")?;
        let r = st.query_map([], |r| Ok((norm_field(&r.get::<_, String>(0)?), r.get(1)?)))?;
        Ok(Ctx { categories: r.collect::<rusqlite::Result<_>>()?, fav_user: 0 })
    }

    /// Run a query: matching tracks (up to `limit`), their albums and artists, and playlists.
    pub fn run_query(&self, q: &str, limit: u32) -> Result<std::result::Result<QueryResult, ParseError>> {
        self.run_query_for(q, limit, 0)
    }

    /// The same, with "is:fav" meaning this person's favourites.
    pub fn run_query_for(&self, q: &str, limit: u32, fav_user: i64) -> Result<std::result::Result<QueryResult, ParseError>> {
        let ast = match parse(q) {
            Ok(Some(a)) => a,
            Ok(None) => return Ok(Ok(QueryResult { tracks: vec![], albums: vec![], artists: vec![], playlists: vec![], total_tracks: 0, total_albums: 0, plain: true, ast: None })),
            Err(e) => return Ok(Err(e)),
        };
        let ctx = Ctx { fav_user, ..self.query_ctx()? };
        let mut params = Vec::new();
        let sql = match ctx.compile(&ast, Target::Track, &mut params) {
            Ok(s) => s,
            Err(e) => return Ok(Err(ParseError { message: e.to_string(), at: 0 })),
        };
        let plain = is_plain(&ast);
        let playlists = {
            let mut pp = Vec::new();
            match ctx.compile(&ast, Target::Playlist, &mut pp) {
                Ok(psql) => {
                    let ids: Vec<i64> = {
                        let c = self.conn.lock();
                        let mut st = c.prepare(&format!("SELECT p.id FROM playlists p WHERE {psql}"))?;
                        let r = st.query_map(rusqlite::params_from_iter(pp.iter()), |r| r.get(0))?;
                        r.collect::<rusqlite::Result<_>>()?
                    };
                    self.playlists()?.into_iter().filter(|p| ids.contains(&p.id)).collect()
                }
                Err(_) => Vec::new(),
            }
        };
        let c = self.conn.lock();
        let p = || rusqlite::params_from_iter(params.iter());
        let tracks = {
            let mut st = c.prepare(&format!("{TRACK_SELECT} WHERE {sql} ORDER BY ar.name COLLATE NOCASE, al.year, al.title COLLATE NOCASE, t.disc_no, t.track_no LIMIT {limit}"))?;
            let r = st.query_map(p(), row_track)?;
            r.collect::<rusqlite::Result<Vec<_>>>()?
        };
        let total_tracks: i64 = c.query_row(&format!("SELECT COUNT(*) {FROM} WHERE {sql}"), p(), |r| r.get(0))?;
        let sub = format!("SELECT t.album_id {FROM} WHERE {sql}");
        let albums = {
            let mut st = c.prepare(&format!("{ALBUM_SELECT} WHERE al.id IN ({sub}) GROUP BY al.id ORDER BY ar.name COLLATE NOCASE, al.year, al.title COLLATE NOCASE LIMIT 500"))?;
            let r = st.query_map(p(), row_album)?;
            r.collect::<rusqlite::Result<Vec<_>>>()?
        };
        let total_albums: i64 = c.query_row(&format!("SELECT COUNT(DISTINCT t.album_id) {FROM} WHERE {sql}"), p(), |r| r.get(0))?;
        // Artists only when the query is about names (words or artist:), not e.g. a genre.
        let wants_artists = mentions(&ast, &["", "artist"]);
        let artists = if !wants_artists {
            Vec::new()
        } else {
            let mut st = c.prepare(&format!(
                "SELECT ar.id, ar.name, COUNT(DISTINCT al.id) FROM artists ar JOIN albums al ON al.artist_id = ar.id
                  WHERE al.id IN ({sub}) GROUP BY ar.id ORDER BY ar.name COLLATE NOCASE LIMIT 60"
            ))?;
            let r = st.query_map(p(), |r| Ok(Artist { id: r.get(0)?, name: r.get(1)?, album_count: r.get(2)? }))?;
            r.collect::<rusqlite::Result<Vec<_>>>()?
        };
        Ok(Ok(QueryResult { tracks, albums, artists, playlists, total_tracks, total_albums, plain, ast: Some(ast) }))
    }

    /// Ids of all tracks matching a query (for playing a search), capped at `max`.
    pub fn query_track_ids(&self, q: &str, max: u32) -> Result<Vec<i64>> {
        self.query_track_ids_for(q, max, 0)
    }

    pub fn query_track_ids_for(&self, q: &str, max: u32, fav_user: i64) -> Result<Vec<i64>> {
        let ast = match parse(q) {
            Ok(Some(a)) => a,
            Ok(None) => return Ok(Vec::new()),
            Err(e) => bail!("{e}"),
        };
        let ctx = Ctx { fav_user, ..self.query_ctx()? };
        let mut params = Vec::new();
        let sql = ctx.compile(&ast, Target::Track, &mut params)?;
        let c = self.conn.lock();
        let mut st = c.prepare(&format!("SELECT t.id {FROM} WHERE {sql} ORDER BY ar.name COLLATE NOCASE, al.year, al.title COLLATE NOCASE, t.disc_no, t.track_no LIMIT {max}"))?;
        let r = st.query_map(rusqlite::params_from_iter(params.iter()), |r| r.get(0))?;
        Ok(r.collect::<rusqlite::Result<_>>()?)
    }
}

/// Whether the query has a positive condition on one of these fields.
fn mentions(n: &Node, fields: &[&str]) -> bool {
    match n {
        Node::And(v) | Node::Or(v) => v.iter().any(|x| mentions(x, fields)),
        Node::Not(_) => false,
        Node::Cond { field, .. } => fields.contains(&field.as_str()) || matches!(field.as_str(), "a" | "by"),
    }
}
