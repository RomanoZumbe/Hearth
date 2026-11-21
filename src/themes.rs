//! UI themes: TOML files in the themes folder, read on every request so new files show up
//! without a restart. See `themes/README.md` for the format.
//!
//! A theme sets colours (`[colors]`) and, since format v2, its look: `[shape]`, `[surface]`,
//! `[background]`, `[cards]` and `[icons]`. Every look key is typed (fixed word lists, numbers
//! with ranges, yes/no), so a theme can never put free text into the page's CSS. A theme may
//! also declare variants (`[variants.<id>]`) that override parts of it; they're listed as
//! `<theme>:<variant>`.

use std::collections::BTreeMap;
use std::path::Path;

use serde::Serialize;
use serde_json::Value as Json;
use toml::Value;

/// Colour tokens a theme may set (CSS custom properties `--<name>` in the web client).
pub const TOKENS: &[&str] = &[
    "bg", "bg-raised", "bg-sunk", "bg-hover", "line", "text", "text-2", "text-3", "accent", "accent-2",
    "accent-ink", "accent-soft", "danger", "ok", "shadow", "sp-lossless", "sp-enhanced", "sp-high", "sp-low",
];
/// Tokens a theme must define; the rest have sensible derivations in the client.
const REQUIRED: &[&str] = &["bg", "bg-raised", "text", "accent"];

/// The type of a look key.
enum Kind {
    /// One of these words.
    Word(&'static [&'static str]),
    /// A number in this range (inclusive).
    Num(f64, f64),
    Bool,
}
use Kind::*;

/// Look sections and their keys. Missing keys mean "Hearth's default" in the client.
const LOOK: &[(&str, &[(&str, Kind)])] = &[
    (
        "shape",
        &[
            ("radius", Num(0.0, 28.0)),
            ("radius-small", Num(0.0, 16.0)),
            ("pills", Word(&["round", "match"])),
            ("density", Word(&["compact", "comfortable", "spacious"])),
            ("font", Word(&["system", "rounded", "serif", "mono", "condensed"])),
            ("font-scale", Num(0.85, 1.25)),
        ],
    ),
    (
        "surface",
        &[
            ("style", Word(&["solid", "glass", "outline", "soft"])),
            ("blur", Num(0.0, 40.0)),
            ("opacity", Num(0.2, 1.0)),
            ("border", Word(&["none", "subtle", "strong"])),
            ("shadow", Word(&["none", "soft", "deep", "glow"])),
            ("noise", Num(0.0, 0.15)),
        ],
    ),
    (
        "background",
        &[
            ("style", Word(&["plain", "gradient", "ambient", "image"])),
            ("angle", Num(0.0, 360.0)),
            ("image", Word(&["wallpaper.webp", "wallpaper.jpg", "wallpaper.png", "wallpaper.avif"])),
            ("dim", Num(0.0, 0.9)),
        ],
    ),
    (
        "cards",
        &[
            ("style", Word(&["plain", "glass", "floating", "wall", "vinyl", "spotlight"])),
            ("title", Word(&["below", "overlay", "hover", "hidden"])),
            ("hover", Word(&["none", "lift", "zoom", "tilt", "glow"])),
            ("size", Word(&["small", "medium", "large"])),
            ("cover-radius", Num(0.0, 50.0)),
            ("reflection", Bool),
        ],
    ),
    ("icons", &[("set", Word(&["hearth", "hearth-bold", "hearth-thin", "lucide", "custom"]))]),
];

/// Look settings by section, e.g. `look["shape"]["radius"] = 14`. Only keys the theme sets.
pub type Look = BTreeMap<String, BTreeMap<String, Json>>;

#[derive(Debug, Clone, Serialize)]
pub struct Theme {
    pub id: String,
    pub name: String,
    pub author: Option<String>,
    /// "dark" or "light": sets the browser's colour scheme (form controls, scrollbars).
    pub variant: String,
    pub colors: BTreeMap<String, String>,
    pub look: Look,
    /// Variants, fully resolved (base merged with the variant's overrides), in file order.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub variants: Vec<Variant>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Variant {
    /// `<theme id>:<variant id>`
    pub id: String,
    pub name: String,
    pub variant: String,
    pub colors: BTreeMap<String, String>,
    pub look: Look,
}

/// CSS functions a colour (or the shadow token) may use.
const COLOR_FUNCTIONS: &[&str] = &["rgb", "rgba", "hsl", "hsla", "hwb", "lab", "lch", "oklab", "oklch", "color-mix"];

/// Only allow plain colour syntax so a theme file can't smuggle anything else into CSS:
/// a few characters, and no functions except colour ones (so no `url(//host/x)`).
fn safe_value(v: &str) -> bool {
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

fn table<'a>(v: &'a Value, what: &str) -> Result<&'a toml::Table, String> {
    v.as_table().ok_or_else(|| format!("`{what}` must be a table"))
}

/// Validated colours from a `[colors]` table; unknown tokens are ignored.
fn colors(v: Option<&Value>, what: &str) -> Result<BTreeMap<String, String>, String> {
    let mut out = BTreeMap::new();
    let Some(v) = v else { return Ok(out) };
    for (k, v) in table(v, what)? {
        if !TOKENS.contains(&k.as_str()) {
            continue; // forward compatible
        }
        match v.as_str() {
            Some(s) if safe_value(s) => {
                out.insert(k.clone(), s.to_string());
            }
            _ => return Err(format!("colour `{k}` has an unsupported value")),
        }
    }
    Ok(out)
}

/// Validated look sections from a theme (or variant) table.
fn look(t: &toml::Table, what: &str) -> Result<Look, String> {
    let mut out = Look::new();
    for (section, keys) in LOOK {
        let Some(v) = t.get(*section) else { continue };
        let sec = table(v, &format!("{what}{section}"))?;
        let mut vals = BTreeMap::new();
        for (key, kind) in keys.iter() {
            let Some(v) = sec.get(*key) else { continue };
            let bad = |hint: String| format!("`{what}{section}.{key}` {hint}");
            let j = match kind {
                Word(words) => match v.as_str() {
                    Some(s) if words.contains(&s) => Json::from(s),
                    _ => return Err(bad(format!("must be one of: {}", words.join(", ")))),
                },
                Num(lo, hi) => match v.as_float().or_else(|| v.as_integer().map(|i| i as f64)) {
                    Some(n) if n >= *lo && n <= *hi => serde_json::Number::from_f64(n).map(Json::Number).ok_or_else(|| bad("isn't a number".into()))?,
                    _ => return Err(bad(format!("must be a number from {lo} to {hi}"))),
                },
                Bool => match v.as_bool() {
                    Some(b) => Json::from(b),
                    None => return Err(bad("must be true or false".into())),
                },
            };
            vals.insert(key.to_string(), j);
        }
        if !vals.is_empty() {
            out.insert(section.to_string(), vals);
        }
    }
    Ok(out)
}

fn light_or_dark(v: Option<&Value>, default: &str) -> String {
    match v.and_then(Value::as_str) {
        Some("light") => "light".into(),
        Some(_) => "dark".into(),
        None => default.into(),
    }
}

/// Variant ids: short, lowercase, URL- and CSS-safe.
fn valid_variant_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 32 && id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

pub fn parse(id: &str, text: &str) -> Result<Theme, String> {
    let t: toml::Table = toml::from_str(text).map_err(|e| e.to_string())?;
    let name = t.get("name").and_then(Value::as_str).ok_or("missing `name`")?.to_string();
    let author = t.get("author").and_then(Value::as_str).map(str::to_string);
    let variant = light_or_dark(t.get("variant"), "dark");
    let colors = colors(Some(t.get("colors").ok_or("missing `[colors]`")?), "colors")?;
    if let Some(missing) = REQUIRED.iter().find(|k| !colors.contains_key(**k)) {
        return Err(format!("missing required colour `{missing}`"));
    }
    let look = look(&t, "")?;
    let mut variants = Vec::new();
    if let Some(v) = t.get("variants") {
        for (vid, vt) in table(v, "variants")? {
            if !valid_variant_id(vid) {
                return Err(format!("variant id `{vid}`: use lowercase letters, digits and dashes"));
            }
            let what = format!("variants.{vid}.");
            let vt = table(vt, &what)?;
            let vname = vt.get("name").and_then(Value::as_str).ok_or_else(|| format!("variant `{vid}` needs a `name`"))?;
            let mut vcolors = colors.clone();
            vcolors.extend(self::colors(vt.get("colors"), &format!("{what}colors"))?);
            let mut vlook = look.clone();
            for (section, vals) in self::look(vt, &what)? {
                vlook.entry(section).or_default().extend(vals);
            }
            variants.push(Variant {
                id: format!("{id}:{vid}"),
                name: vname.to_string(),
                variant: light_or_dark(vt.get("variant"), &variant),
                colors: vcolors,
                look: vlook,
            });
        }
    }
    Ok(Theme { id: id.to_string(), name, author, variant, colors, look, variants })
}

/// All valid themes in `dir`, sorted by name. Invalid files are skipped with a warning.
pub fn list(dir: &Path) -> Vec<Theme> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut out: Vec<Theme> = entries
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "toml"))
        .filter_map(|e| {
            let path = e.path();
            let id = path.file_stem()?.to_string_lossy().into_owned();
            let text = std::fs::read_to_string(&path).ok()?;
            match parse(&id, &text) {
                Ok(t) => Some(t),
                Err(err) => {
                    tracing::warn!("theme {}: {err}", path.display());
                    None
                }
            }
        })
        .collect();
    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: &str = "name = \"X\"\n[colors]\nbg = \"#000\"\nbg-raised = \"#111\"\ntext = \"#fff\"\naccent = \"#f00\"\n";

    #[test]
    fn parses_and_validates() {
        let t = parse("x", "name = \"X\"\nvariant = \"light\"\n[colors]\nbg = \"#fff\"\nbg-raised = \"#eee\"\ntext = \"#111\"\naccent = \"rgb(10, 20, 30)\"\nbogus = \"#000\"\n").unwrap();
        assert_eq!(t.variant, "light");
        assert!(!t.colors.contains_key("bogus"));
        assert!(t.look.is_empty() && t.variants.is_empty(), "v1 files have no look");
        assert!(parse("y", "name = \"Y\"\n[colors]\nbg = \"#000\"\n").unwrap_err().contains("missing"));
        let evil = "name = \"E\"\n[colors]\nbg = \"#000;}body{display:none\"\nbg-raised = \"#111\"\ntext = \"#fff\"\naccent = \"#f00\"\n";
        assert!(parse("e", evil).is_err());
        for ok in ["#fff", "rebeccapurple", "rgba(0, 0, 0, .4)", "0 10px 30px rgba(0,0,0,.45)", "color-mix(in srgb, #fff 20%, transparent)", "oklch(70% 0.1 200)"] {
            assert!(safe_value(ok), "{ok}");
        }
        for bad in ["url(//evil.example/x.png)", "URL(x)", "image-set(x 1x)", "var(--x)", "expression(alert(1))", "rgb(0 0 0) url(x)"] {
            assert!(!safe_value(bad), "{bad}");
        }
    }

    #[test]
    fn look_sections_are_typed() {
        let t = parse(
            "x",
            &format!(
                "{BASE}[shape]\nradius = 14\nfont-scale = 0.95\ndensity = \"compact\"\nfont = \"condensed\"\nunknown = 1\n\
                 [surface]\nstyle = \"glass\"\nblur = 18.5\n[background]\nstyle = \"image\"\nimage = \"wallpaper.webp\"\n\
                 [cards]\nstyle = \"vinyl\"\nreflection = true\n[icons]\nset = \"hearth-thin\"\n[future]\nx = 1\n"
            ),
        )
        .unwrap();
        assert_eq!(t.look["shape"]["radius"], serde_json::json!(14.0));
        assert_eq!(t.look["shape"]["density"], "compact");
        assert!(!t.look["shape"].contains_key("unknown"), "unknown keys are ignored");
        assert_eq!(t.look["surface"]["blur"], serde_json::json!(18.5));
        assert_eq!(t.look["cards"]["reflection"], true);
        assert_eq!(t.look["icons"]["set"], "hearth-thin");
        assert!(!t.look.contains_key("future"));
        let json = serde_json::to_value(&t).unwrap();
        assert_eq!(json["look"]["background"]["image"], "wallpaper.webp");

        for (bad, why) in [
            ("[shape]\nradius = 29", "out of range"),
            ("[shape]\nradius = \"14px\"", "string for a number"),
            ("[shape]\nfont = \"url(evil.woff2)\"", "free text for a word"),
            ("[surface]\nstyle = \"glass;}body{display:none\"", "CSS injection"),
            ("[background]\nimage = \"../../etc/passwd\"", "asset outside the list"),
            ("[background]\nimage = \"https://example.com/x.png\"", "URL"),
            ("[cards]\nreflection = \"yes\"", "string for a bool"),
        ] {
            assert!(parse("x", &format!("{BASE}{bad}\n")).is_err(), "{why} must be refused");
        }
        assert!(parse("x", &format!("shape = 3\n{BASE}")).is_err(), "a section that isn't a table is refused");
    }

    #[test]
    fn variants_override_the_base() {
        let t = parse(
            "neon",
            &format!(
                "{BASE}[shape]\nradius = 10\nfont = \"system\"\n\
                 [variants.compact]\nname = \"Compact\"\nshape = {{ radius = 4, density = \"compact\" }}\n\
                 [variants.paper]\nname = \"Paper\"\nvariant = \"light\"\ncolors = {{ bg = \"#fff\" }}\n"
            ),
        )
        .unwrap();
        assert_eq!(t.variants.len(), 2);
        let (c, p) = (&t.variants[0], &t.variants[1]);
        assert_eq!((c.id.as_str(), c.name.as_str()), ("neon:compact", "Compact"), "file order, prefixed id");
        assert_eq!(c.look["shape"]["radius"], serde_json::json!(4.0));
        assert_eq!(c.look["shape"]["font"], "system", "unset keys come from the base");
        assert_eq!(c.variant, "dark");
        assert_eq!(c.colors["bg"], "#000");
        assert_eq!((p.variant.as_str(), p.colors["bg"].as_str(), p.colors["accent"].as_str()), ("light", "#fff", "#f00"));
        assert_eq!(t.look["shape"]["radius"], serde_json::json!(10.0), "base unchanged");

        for bad in [
            "[variants.x]\nshape = { radius = 4 }",               // no name
            "[variants.X]\nname = \"Upper\"",                      // bad id
            "[variants.\"a:b\"]\nname = \"Colon\"",                // bad id
            "[variants.x]\nname = \"X\"\nshape = { radius = 99 }", // validated like the base
            "[variants.x]\nname = \"X\"\ncolors = { bg = \"url(x)\" }",
        ] {
            assert!(parse("x", &format!("{BASE}{bad}\n")).is_err(), "{bad}");
        }
    }

    #[test]
    fn bundled_themes_parse() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("themes");
        let files = std::fs::read_dir(&dir).unwrap().flatten().filter(|e| e.path().extension().is_some_and(|x| x == "toml")).count();
        let themes = list(&dir);
        assert_eq!(themes.len(), files, "every bundled theme is valid");
        let neon = themes.iter().find(|t| t.id == "neon-tokyo").expect("Neon Tokyo");
        assert!(neon.look.is_empty(), "the Neon Tokyo base keeps today's look");
        assert!(neon.variants.len() >= 2, "Neon Tokyo shows off the theme options as variants");
    }
}
