//! Shared rules for theme files (UI themes in `themes.rs`, wave themes in `waves.rs`): typed
//! sections (fixed words, numbers with ranges, yes/no), safe colour values, ids, asset file
//! types and new custom ids. Whatever a file says, only values that pass these checks reach
//! the page, so a theme file can't put free text into CSS or code.

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::Value as Json;
use toml::Value;

/// The type of a section key.
pub enum Kind {
    /// One of these words.
    Word(&'static [&'static str]),
    /// A number in this range (inclusive).
    Num(f64, f64),
    Bool,
    /// A colour (see [`safe_color`]) or one of these token names.
    Color(&'static [&'static str]),
}

/// Sections and their keys.
pub type Schema = &'static [(&'static str, &'static [(&'static str, Kind)])];

/// Values by section, e.g. `look["shape"]["radius"] = 14`. Only keys the file sets.
pub type Sections = BTreeMap<String, BTreeMap<String, Json>>;

pub fn table<'a>(v: &'a Value, what: &str) -> Result<&'a toml::Table, String> {
    v.as_table().ok_or_else(|| format!("`{what}` must be a table"))
}

/// CSS functions a colour (or a shadow) may use.
const COLOR_FUNCTIONS: &[&str] = &["rgb", "rgba", "hsl", "hsla", "hwb", "lab", "lch", "oklab", "oklch", "color-mix"];

/// Plain colour syntax only: a few characters, and no functions except colour ones (so no
/// `url(//host/x)` and no `var()`).
pub fn safe_value(v: &str) -> bool {
    if v.is_empty() || v.len() > 120 || !v.chars().all(|c| c.is_ascii_alphanumeric() || " #(),.%-/".contains(c)) {
        return false;
    }
    let mut word = String::new();
    for c in v.chars() {
        if c.is_ascii_alphanumeric() || c == '-' {
            word.push(c.to_ascii_lowercase());
        } else {
            if c == '(' && !COLOR_FUNCTIONS.contains(&word.as_str()) {
                return false;
            }
            word.clear();
        }
    }
    true
}

/// A single colour a canvas can use and the web app can mix: `#rgb`, `#rgba`, `#rrggbb`,
/// `#rrggbbaa`, or `rgb()`/`rgba()`/`hsl()`/`hsla()` with plain numbers.
pub fn safe_color(v: &str) -> bool {
    if let Some(hex) = v.strip_prefix('#') {
        return [3, 4, 6, 8].contains(&hex.len()) && hex.chars().all(|c| c.is_ascii_hexdigit());
    }
    let Some((f, rest)) = v.split_once('(') else { return false };
    let Some(args) = rest.strip_suffix(')') else { return false };
    ["rgb", "rgba", "hsl", "hsla"].contains(&f.trim())
        && args.len() <= 60
        && args.chars().all(|c| c.is_ascii_digit() || " ,.%/-".contains(c) || c == 'd' || c == 'e' || c == 'g')
        && args.split(|c| c == ',' || c == ' ' || c == '/').filter(|s| !s.is_empty()).count() >= 3
}

/// Validated sections of `schema` from a table (`what` prefixes error messages, e.g.
/// "variants.soft."). Unknown sections are left alone; unknown keys in a known section are
/// refused when `strict`, else ignored.
pub fn sections(t: &toml::Table, schema: Schema, what: &str, strict: bool) -> Result<Sections, String> {
    let mut out = Sections::new();
    for (section, keys) in schema {
        let Some(v) = t.get(*section) else { continue };
        let sec = table(v, &format!("{what}{section}"))?;
        if strict {
            if let Some(k) = sec.keys().find(|k| !keys.iter().any(|(name, _)| name == k)) {
                return Err(format!("`{what}{section}.{k}` isn't a known setting (known: {})", keys.iter().map(|k| k.0).collect::<Vec<_>>().join(", ")));
            }
        }
        let mut vals = BTreeMap::new();
        for (key, kind) in keys.iter() {
            let Some(v) = sec.get(*key) else { continue };
            vals.insert(key.to_string(), value(v, kind, &format!("{what}{section}.{key}"))?);
        }
        if !vals.is_empty() {
            out.insert(section.to_string(), vals);
        }
    }
    Ok(out)
}

/// One checked value.
pub fn value(v: &Value, kind: &Kind, what: &str) -> Result<Json, String> {
    let bad = |hint: String| format!("`{what}` {hint}");
    Ok(match kind {
        Kind::Word(words) => match v.as_str() {
            Some(s) if words.contains(&s) => Json::from(s),
            _ => return Err(bad(format!("must be one of: {}", words.join(", ")))),
        },
        Kind::Num(lo, hi) => match v.as_float().or_else(|| v.as_integer().map(|i| i as f64)) {
            Some(n) if n >= *lo && n <= *hi => serde_json::Number::from_f64(n).map(Json::Number).ok_or_else(|| bad("isn't a number".into()))?,
            _ => return Err(bad(format!("must be a number from {lo} to {hi}"))),
        },
        Kind::Bool => match v.as_bool() {
            Some(b) => Json::from(b),
            None => return Err(bad("must be true or false".into())),
        },
        Kind::Color(tokens) => match v.as_str() {
            Some(s) if tokens.contains(&s) || safe_color(s) => Json::from(s),
            _ => return Err(bad(format!("must be a colour (#rrggbb, rgb(), rgba(), hsl()) or one of: {}", tokens.join(", ")))),
        },
    })
}

/// Turn checked section values back into a TOML table (for writing files made in the app).
pub fn to_toml(vals: &serde_json::Map<String, Json>, keys: &[(&str, Kind)]) -> toml::Table {
    let mut sec = toml::Table::new();
    for (key, _) in keys {
        let Some(v) = vals.get(*key) else { continue };
        let tv = match v {
            Json::String(s) => Value::String(s.clone()),
            Json::Bool(b) => Value::Boolean(*b),
            Json::Number(n) => match (n.as_i64(), n.as_f64()) {
                (Some(i), _) => Value::Integer(i),
                (None, Some(f)) if f.fract() == 0.0 && f.abs() < 1e9 => Value::Integer(f as i64),
                (None, Some(f)) => Value::Float((f * 1000.0).round() / 1000.0),
                _ => continue,
            },
            _ => continue,
        };
        sec.insert(key.to_string(), tv);
    }
    sec
}

/// Variant ids: short, lowercase, URL- and CSS-safe.
pub fn valid_variant_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 32 && id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// Theme ids that may name a file or folder: letters, digits, `-` and `_`.
pub fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// Does the start of a file match its type (by extension)?
pub fn magic_ok(name: &str, head: &[u8]) -> bool {
    match name.rsplit('.').next() {
        Some("webp") => head.len() >= 12 && &head[..4] == b"RIFF" && &head[8..12] == b"WEBP",
        Some("jpg") => head.starts_with(&[0xFF, 0xD8, 0xFF]),
        Some("png") => head.starts_with(b"\x89PNG\r\n\x1a\n"),
        Some("avif") => head.len() >= 12 && &head[4..8] == b"ftyp" && (&head[8..12] == b"avif" || &head[8..12] == b"avis"),
        Some("woff2") => head.starts_with(b"wOF2"),
        Some("svg") => head.iter().find(|b| !b.is_ascii_whitespace() && **b != 0xEF && **b != 0xBB && **b != 0xBF) == Some(&b'<'),
        _ => false,
    }
}

/// Check an asset file against `(name, content type, max size)` entries; returns the type.
pub fn check_asset_file(path: &Path, name: &str, assets: &[(&str, &'static str, u64)]) -> Result<&'static str, String> {
    let (_, ctype, max) = assets.iter().find(|a| a.0 == name).ok_or_else(|| format!("`{name}` isn't a known asset"))?;
    let meta = std::fs::metadata(path).map_err(|e| format!("{name}: {e}"))?;
    if !meta.is_file() || meta.len() > *max {
        return Err(format!("{name} is larger than {} KB", max >> 10));
    }
    let mut head = [0u8; 16];
    let n = std::io::Read::read(&mut std::fs::File::open(path).map_err(|e| format!("{name}: {e}"))?, &mut head).unwrap_or(0);
    if !magic_ok(name, &head[..n]) {
        return Err(format!("{name} isn't a valid {} file", name.rsplit('.').next().unwrap_or("")));
    }
    Ok(ctype)
}

/// `<prefix><name as slug>`, unique among the files `taken` reports.
pub fn new_custom_id(prefix: &str, name: &str, fallback: &str, taken: impl Fn(&str) -> bool) -> String {
    let mut slug: String = name.to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    slug = slug.split('-').filter(|s| !s.is_empty()).collect::<Vec<_>>().join("-");
    slug.truncate(40);
    if slug.is_empty() {
        slug = fallback.into();
    }
    let base = format!("{prefix}{slug}");
    let mut id = base.clone();
    let mut n = 2;
    while taken(&id) {
        id = format!("{base}-{n}");
        n += 1;
    }
    id
}

/// A name for something made in the app: 1–60 characters, no control characters.
pub fn clean_name(name: &str) -> Result<String, String> {
    let n = name.trim();
    if n.is_empty() || n.chars().count() > 60 || n.chars().any(char::is_control) {
        return Err("a name of 1 to 60 characters".into());
    }
    Ok(n.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours() {
        for ok in ["#fff", "#ff3cac", "#ff3cac80", "rgb(10, 20, 30)", "rgba(0,0,0,.4)", "hsl(200 50% 40%)", "hsla(200deg, 50%, 40%, 0.5)"] {
            assert!(safe_color(ok), "{ok}");
        }
        for bad in ["red", "url(x)", "var(--accent)", "#12", "rgb(1)", "rgb(1,2,3", "color-mix(in srgb, #fff, #000)", "#fff;x"] {
            assert!(!safe_color(bad), "{bad}");
        }
        assert!(safe_value("color-mix(in srgb, #fff 20%, transparent)") && !safe_value("url(//x)"));
    }

    #[test]
    fn strict_sections_name_unknown_keys() {
        const S: Schema = &[("shape", &[("size", Kind::Num(1.0, 5.0)), ("tint", Kind::Color(&["accent"]))])];
        let t: toml::Table = toml::from_str("[shape]\nsize = 3\ntint = \"accent\"").unwrap();
        let v = sections(&t, S, "", true).unwrap();
        assert_eq!(v["shape"]["size"], 3.0);
        let bad: toml::Table = toml::from_str("[shape]\nsizee = 3").unwrap();
        assert!(sections(&bad, S, "", true).unwrap_err().contains("sizee"));
        assert!(sections(&bad, S, "", false).is_ok(), "lenient mode ignores unknown keys");
        let out: toml::Table = toml::from_str("[shape]\ntint = \"url(x)\"").unwrap();
        assert!(sections(&out, S, "", true).is_err());
        assert_eq!(new_custom_id("custom-", "My Wave!", "wave", |id| id == "custom-my-wave"), "custom-my-wave-2");
    }
}
