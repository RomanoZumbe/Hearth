//! UI themes: TOML files in the themes folder, read on every request so new files show up
//! without a restart. See `themes/README.md` for the format.
//!
//! A theme sets colours (`[colors]`) and, since format v2, its look: `[shape]`, `[surface]`,
//! `[background]`, `[cards]` and `[icons]`. Every look key is typed (fixed word lists, numbers
//! with ranges, yes/no), so a theme can never put free text into the page's CSS. A theme may
//! also declare variants (`[variants.<id>]`) that override parts of it; they're listed as
//! `<theme>:<variant>`.
//!
//! A theme is either `themes/<id>.toml` or a folder `themes/<id>/theme.toml` with assets next
//! to it (a wallpaper, fonts), served by `GET /api/themes/<id>/<asset>`. Asset names are fixed
//! and checked (type by magic bytes, size), and a theme refers to them by name only.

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
            ("font", Word(&["system", "rounded", "serif", "mono", "condensed", "file"])),
            ("heading-font", Word(&["system", "rounded", "serif", "mono", "condensed", "file"])),
            ("font-fallback", Word(&["system", "rounded", "serif", "mono", "condensed"])),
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
            ("header", Word(&["classic", "hero", "centred"])),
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
    /// A layout preset the theme suggests (`layout-preset`); the user decides.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub layout_preset: Option<String>,
    /// Asset files of a folder theme (fixed names, checked), e.g. `wallpaper.webp`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub assets: Vec<String>,
    /// Made in the app (`custom-…`): can be changed and removed there. Bundled themes can't.
    pub custom: bool,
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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub layout_preset: Option<String>,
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

fn layout_preset(v: Option<&Value>, what: &str) -> Result<Option<String>, String> {
    match v {
        None => Ok(None),
        Some(v) => match v.as_str() {
            Some(p) if crate::appearance::PRESETS.contains(&p) => Ok(Some(p.to_string())),
            _ => Err(format!("`{what}layout-preset` must be one of: {}", crate::appearance::PRESETS.join(", "))),
        },
    }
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

/// Asset files a folder theme may contain: name, content type, size limit.
pub const ASSETS: &[(&str, &str, u64)] = &[
    ("wallpaper.webp", "image/webp", 8 << 20),
    ("wallpaper.jpg", "image/jpeg", 8 << 20),
    ("wallpaper.png", "image/png", 8 << 20),
    ("wallpaper.avif", "image/avif", 8 << 20),
    ("font.woff2", "font/woff2", 1 << 20),
    ("font-bold.woff2", "font/woff2", 1 << 20),
    ("icons.svg", "image/svg+xml", 256 << 10),
];

/// Does the start of the file match the asset's type?
fn magic_ok(name: &str, head: &[u8]) -> bool {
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

/// Check one asset file; returns its content type.
fn check_asset(path: &Path, name: &str) -> Result<&'static str, String> {
    let (_, ctype, max) = ASSETS.iter().find(|a| a.0 == name).ok_or_else(|| format!("`{name}` isn't a theme asset"))?;
    let meta = std::fs::metadata(path).map_err(|e| format!("{name}: {e}"))?;
    if !meta.is_file() || meta.len() > *max {
        return Err(format!("{name} is larger than {} MB", max >> 20));
    }
    let mut head = [0u8; 16];
    let n = std::io::Read::read(&mut std::fs::File::open(path).map_err(|e| format!("{name}: {e}"))?, &mut head).unwrap_or(0);
    if !magic_ok(name, &head[..n]) {
        return Err(format!("{name} isn't a valid {} file", name.rsplit('.').next().unwrap_or("")));
    }
    if name == "icons.svg" {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{name}: {e}"))?;
        sanitize_icons(&text).map_err(|e| format!("{name}: {e}"))?;
    }
    Ok(ctype)
}

/// Theme ids that may name a folder: letters, digits, `-` and `_`.
fn valid_theme_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// An asset of a folder theme: (bytes, content type, ETag). `None` if there is no such
/// (valid) asset.
pub fn asset(dir: &Path, id: &str, name: &str) -> Option<(Vec<u8>, &'static str, String)> {
    if !valid_theme_id(id) || !dir.join(id).join("theme.toml").is_file() {
        return None;
    }
    let path = dir.join(id).join(name);
    let ctype = check_asset(&path, name).ok()?; // name must be in ASSETS, so no path tricks
    let meta = std::fs::metadata(&path).ok()?;
    let mtime = meta.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs();
    let mut data = std::fs::read(&path).ok()?;
    if name == "icons.svg" {
        data = sanitize_icons(&String::from_utf8(data).ok()?).ok()?.into_bytes();
    }
    Some((data, ctype, format!("\"{:x}-{:x}\"", meta.len(), mtime)))
}

/// Elements an icon may use (SVG shapes and groups; no text, images, links, scripts, styles,
/// gradients or references).
const ICON_ELEMENTS: &[&str] = &["g", "path", "circle", "ellipse", "rect", "line", "polyline", "polygon"];
/// Classes the web app colours: a1/a2 stroke in accent/accent-2, f1/f2 fill, soft = faded.
const ICON_CLASSES: &[&str] = &["a1", "a2", "f1", "f2", "soft"];

/// Is `v` a safe value for icon attribute `k`? Unknown attributes are dropped, not refused.
fn icon_attr_ok(k: &str, v: &str) -> Option<bool> {
    let chars = |extra: &str| v.len() <= 8192 && v.chars().all(|c| c.is_ascii_digit() || " .,-+eE".contains(c) || extra.contains(c));
    Some(match k {
        "d" => v.len() <= 8192 && v.chars().all(|c| c.is_ascii_digit() || " .,-+eEMmLlHhVvCcSsQqTtAaZz\n\t".contains(c)),
        "cx" | "cy" | "r" | "rx" | "ry" | "x" | "y" | "x1" | "y1" | "x2" | "y2" | "width" | "height" | "stroke-width" | "opacity"
        | "fill-opacity" | "stroke-opacity" | "stroke-dashoffset" | "points" | "stroke-dasharray" => chars("%"),
        "viewBox" => chars(""),
        "transform" => {
            chars("()abcdefghijklmnopqrstuvwxyzXY")
                && v.split(|c: char| !c.is_ascii_alphabetic()).filter(|w| !w.is_empty() && *w != "e" && *w != "E").all(|w| ["matrix", "translate", "scale", "rotate", "skewX", "skewY"].contains(&w))
        }
        "fill" | "stroke" => {
            ["none", "currentColor", "transparent"].contains(&v)
                || (v.starts_with('#') && (4..=9).contains(&v.len()) && v[1..].chars().all(|c| c.is_ascii_hexdigit()))
        }
        "stroke-linecap" => ["butt", "round", "square"].contains(&v),
        "stroke-linejoin" => ["miter", "round", "bevel"].contains(&v),
        "fill-rule" | "clip-rule" => ["nonzero", "evenodd"].contains(&v),
        "class" => v.split_whitespace().all(|c| ICON_CLASSES.contains(&c)),
        _ => return None,
    })
}

fn xml_escape(v: &str) -> String {
    v.replace('&', "&amp;").replace('<', "&lt;").replace('"', "&quot;")
}

/// Rebuild a theme's `icons.svg` from allowed parts only: `<symbol id="i-…|z-…">` elements
/// (anywhere in the file) with shapes and groups, geometry and paint attributes with checked
/// values, and the classes above. Everything else (scripts, event handlers, styles, links,
/// `href`s, foreign content, text, entities) is left out. Fails on files that aren't SVG or
/// hold no usable symbol.
pub fn sanitize_icons(text: &str) -> Result<String, String> {
    if text.len() > 256 << 10 {
        return Err("larger than 256 KB".into());
    }
    let doc = roxmltree::Document::parse(text).map_err(|e| format!("not valid XML: {e}"))?; // DTDs (entities) are refused
    let root = doc.root_element();
    if root.tag_name().name() != "svg" {
        return Err("not an SVG file".into());
    }
    let svg_ns = |n: &roxmltree::Node| matches!(n.tag_name().namespace(), None | Some("http://www.w3.org/2000/svg"));
    fn attrs(n: &roxmltree::Node, out: &mut String) {
        for a in n.attributes() {
            if a.namespace().is_some() {
                continue; // xlink:href and friends
            }
            if icon_attr_ok(a.name(), a.value()) == Some(true) {
                out.push_str(&format!(" {}=\"{}\"", a.name(), xml_escape(a.value())));
            }
        }
    }
    fn children(n: roxmltree::Node, depth: usize, count: &mut usize, out: &mut String) {
        for c in n.children().filter(|c| c.is_element()) {
            let name = c.tag_name().name();
            *count += 1;
            if depth > 8 || *count > 20_000 || !ICON_ELEMENTS.contains(&name) || !matches!(c.tag_name().namespace(), None | Some("http://www.w3.org/2000/svg")) {
                continue;
            }
            out.push('<');
            out.push_str(name);
            attrs(&c, out);
            out.push('>');
            children(c, depth + 1, count, out);
            out.push_str(&format!("</{name}>"));
        }
    }
    let mut out = String::from("<svg xmlns=\"http://www.w3.org/2000/svg\">");
    let (mut symbols, mut count) = (0, 0);
    for sym in root.descendants().filter(|n| n.is_element() && n.tag_name().name() == "symbol" && svg_ns(n)) {
        let Some(id) = sym.attribute("id") else { continue };
        let id_ok = (id.starts_with("i-") || id.starts_with("z-")) && id.len() <= 42 && id[2..].chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-') && id.len() > 2;
        if !id_ok || symbols >= 500 {
            continue;
        }
        out.push_str(&format!("<symbol id=\"{id}\""));
        let mut a = String::new();
        attrs(&sym, &mut a);
        out.push_str(&a);
        out.push('>');
        children(sym, 0, &mut count, &mut out);
        out.push_str("</symbol>");
        symbols += 1;
    }
    out.push_str("</svg>");
    if symbols == 0 {
        return Err("no <symbol id=\"i-…\"> or <symbol id=\"z-…\"> in it".into());
    }
    Ok(out)
}

/// Asset references must point at files the theme has.
fn check_refs(look: &Look, assets: &[String], what: &str) -> Result<(), String> {
    if let Some(img) = look.get("background").and_then(|b| b.get("image")).and_then(Json::as_str) {
        if !assets.iter().any(|a| a == img) {
            return Err(format!("{what}background.image: `{img}` isn't in the theme's folder"));
        }
    }
    if look.get("icons").and_then(|i| i.get("set")).and_then(Json::as_str) == Some("custom") && !assets.iter().any(|a| a == "icons.svg") {
        return Err(format!("{what}icons.set = \"custom\" needs icons.svg in the theme's folder"));
    }
    for key in ["font", "heading-font"] {
        if look.get("shape").and_then(|s| s.get(key)).and_then(Json::as_str) == Some("file") && !assets.iter().any(|a| a == "font.woff2") {
            return Err(format!("{what}shape.{key} = \"file\" needs font.woff2 in the theme's folder"));
        }
    }
    Ok(())
}

/// A single-file theme (no assets).
pub fn parse(id: &str, text: &str) -> Result<Theme, String> {
    parse_with_assets(id, text, Vec::new())
}

/// A theme whose folder holds `assets` (already checked).
pub fn parse_with_assets(id: &str, text: &str, assets: Vec<String>) -> Result<Theme, String> {
    let t: toml::Table = toml::from_str(text).map_err(|e| e.to_string())?;
    let name = t.get("name").and_then(Value::as_str).ok_or("missing `name`")?.to_string();
    let author = t.get("author").and_then(Value::as_str).map(str::to_string);
    let variant = light_or_dark(t.get("variant"), "dark");
    let colors = colors(Some(t.get("colors").ok_or("missing `[colors]`")?), "colors")?;
    if let Some(missing) = REQUIRED.iter().find(|k| !colors.contains_key(**k)) {
        return Err(format!("missing required colour `{missing}`"));
    }
    let look = look(&t, "")?;
    check_refs(&look, &assets, "")?;
    let preset = layout_preset(t.get("layout-preset"), "")?;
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
            check_refs(&vlook, &assets, &what)?;
            variants.push(Variant {
                id: format!("{id}:{vid}"),
                name: vname.to_string(),
                variant: light_or_dark(vt.get("variant"), &variant),
                colors: vcolors,
                look: vlook,
                layout_preset: layout_preset(vt.get("layout-preset"), &what)?.or_else(|| preset.clone()),
            });
        }
    }
    Ok(Theme { id: id.to_string(), name, author, variant, colors, look, layout_preset: preset, assets, custom: is_custom(id), variants })
}

/// All valid themes in `dir` (`<id>.toml` files and `<id>/theme.toml` folders), sorted by
/// name. Invalid themes and assets are skipped with a warning.
/// The valid assets in a theme folder (invalid ones are logged and left out).
fn folder_assets(path: &Path, id: &str) -> Vec<String> {
    ASSETS
        .iter()
        .filter(|a| path.join(a.0).exists())
        .filter_map(|a| match check_asset(&path.join(a.0), a.0) {
            Ok(_) => Some(a.0.to_string()),
            Err(err) => {
                tracing::warn!("theme {id}: {err}");
                None
            }
        })
        .collect()
}

pub fn list(dir: &Path) -> Vec<Theme> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut out: Vec<Theme> = entries
        .flatten()
        .filter_map(|e| {
            let path = e.path();
            let (id, file, assets) = if path.is_dir() {
                let id = path.file_name()?.to_string_lossy().into_owned();
                let file = path.join("theme.toml");
                if !file.is_file() {
                    return None;
                }
                if !valid_theme_id(&id) {
                    tracing::warn!("theme folder {}: use letters, digits, - and _ in the name", path.display());
                    return None;
                }
                let assets = folder_assets(&path, &id);
                (id, file, assets)
            } else if path.extension().is_some_and(|x| x == "toml") {
                (path.file_stem()?.to_string_lossy().into_owned(), path.clone(), Vec::new())
            } else {
                return None;
            };
            let text = std::fs::read_to_string(&file).ok()?;
            match parse_with_assets(&id, &text, assets) {
                Ok(t) => Some(t),
                Err(err) => {
                    tracing::warn!("theme {}: {err}", file.display());
                    None
                }
            }
        })
        .collect();
    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    out
}

// ---------- editing (the in-app theme editor) ----------
// Themes made in the app have ids starting with "custom-"; only those can be written or
// removed, so bundled themes are never touched. Files are always written from validated
// values (re-parsed before writing), never copied from the request.

pub const CUSTOM_PREFIX: &str = "custom-";

pub fn is_custom(id: &str) -> bool {
    id.len() > CUSTOM_PREFIX.len() && id.starts_with(CUSTOM_PREFIX) && valid_theme_id(id)
}

/// What the editor sends.
#[derive(Debug, Default, serde::Deserialize)]
pub struct SaveRequest {
    /// An existing custom theme to overwrite; none = a new theme.
    #[serde(default)]
    pub id: Option<String>,
    pub name: String,
    #[serde(default)]
    pub variant: Option<String>,
    #[serde(default)]
    pub colors: BTreeMap<String, String>,
    #[serde(default)]
    pub look: BTreeMap<String, serde_json::Map<String, Json>>,
    #[serde(default)]
    pub layout_preset: Option<String>,
    /// A theme (or `<theme>:<variant>`) whose wallpaper, fonts and icons the new one uses:
    /// they're copied into its folder.
    #[serde(default)]
    pub from: Option<String>,
}

#[derive(Debug, PartialEq)]
pub enum EditError {
    Bad(String),
    NotFound,
    /// Only themes made in the app can be changed.
    Bundled,
    Io(String),
}

impl std::fmt::Display for EditError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            EditError::Bad(m) | EditError::Io(m) => f.write_str(m),
            EditError::NotFound => f.write_str("no such theme"),
            EditError::Bundled => f.write_str("bundled themes can't be changed; save a copy instead"),
        }
    }
}

fn io(e: std::io::Error) -> EditError {
    EditError::Io(format!("couldn't write to the themes folder: {e}"))
}

/// `custom-<name as slug>`, unique in `dir`.
fn new_custom_id(dir: &Path, name: &str) -> String {
    let mut slug: String = name.to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    slug = slug.split('-').filter(|s| !s.is_empty()).collect::<Vec<_>>().join("-");
    slug.truncate(40);
    if slug.is_empty() {
        slug = "theme".into();
    }
    let base = format!("{CUSTOM_PREFIX}{slug}");
    let taken = |id: &str| dir.join(id).exists() || dir.join(format!("{id}.toml")).exists();
    let mut id = base.clone();
    let mut n = 2;
    while taken(&id) {
        id = format!("{base}-{n}");
        n += 1;
    }
    id
}

/// The TOML text for a theme, from checked parts only.
fn build_toml(req: &SaveRequest) -> Result<String, EditError> {
    let name = req.name.trim();
    if name.is_empty() || name.chars().count() > 60 || name.chars().any(char::is_control) {
        return Err(EditError::Bad("a name of 1 to 60 characters".into()));
    }
    let mut t = toml::Table::new();
    t.insert("name".into(), Value::String(name.into()));
    t.insert("author".into(), Value::String("Made in Hearth".into()));
    t.insert("variant".into(), Value::String(if req.variant.as_deref() == Some("light") { "light" } else { "dark" }.into()));
    t.insert("version".into(), Value::Integer(2));
    if let Some(p) = &req.layout_preset {
        t.insert("layout-preset".into(), Value::String(p.clone()));
    }
    let mut colors = toml::Table::new();
    for (k, v) in &req.colors {
        if TOKENS.contains(&k.as_str()) {
            colors.insert(k.clone(), Value::String(v.clone()));
        }
    }
    t.insert("colors".into(), Value::Table(colors));
    for (section, keys) in LOOK {
        let Some(vals) = req.look.get(*section) else { continue };
        let mut sec = toml::Table::new();
        for (key, _) in keys.iter() {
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
        if !sec.is_empty() {
            t.insert(section.to_string(), Value::Table(sec));
        }
    }
    toml::to_string(&t).map_err(|e| EditError::Bad(e.to_string()))
}

/// Assets a look refers to (with the extra files that go with them).
fn referenced_assets(look: &Look) -> Vec<&'static str> {
    let mut out = Vec::new();
    let s = |sec: &str, key: &str| look.get(sec).and_then(|m| m.get(key)).and_then(Json::as_str).map(str::to_string);
    if let Some(img) = s("background", "image") {
        if let Some(a) = ASSETS.iter().find(|a| a.0 == img) {
            out.push(a.0);
        }
    }
    if s("shape", "font").as_deref() == Some("file") || s("shape", "heading-font").as_deref() == Some("file") {
        out.extend(["font.woff2", "font-bold.woff2", "LICENSE-font.txt"]);
    }
    if s("icons", "set").as_deref() == Some("custom") {
        out.push("icons.svg");
    }
    out
}

/// Create or overwrite a theme made in the app.
pub fn save(dir: &Path, req: &SaveRequest) -> Result<Theme, EditError> {
    let id = match &req.id {
        Some(id) if !is_custom(id) => return Err(EditError::Bundled),
        Some(id) if !(dir.join(format!("{id}.toml")).is_file() || dir.join(id).join("theme.toml").is_file()) => return Err(EditError::NotFound),
        Some(id) => id.clone(),
        None => new_custom_id(dir, &req.name),
    };
    let text = build_toml(req)?;
    // a first parse (without assets) to learn which assets the look needs
    let draft: toml::Table = toml::from_str(&text).map_err(|e| EditError::Bad(e.to_string()))?;
    let wanted = referenced_assets(&look(&draft, "").map_err(EditError::Bad)?);
    let folder = dir.join(&id);
    let source = req.from.as_deref().map(|f| f.split(':').next().unwrap_or(f).to_string());
    if let Some(src) = &source {
        if !valid_theme_id(src) {
            return Err(EditError::Bad("from: not a theme id".into()));
        }
    }
    let needs_folder = folder.is_dir() || !wanted.is_empty();
    // assets the new theme will have: those already in its folder, plus copies from `from`
    let mut copies = Vec::new();
    for name in &wanted {
        if folder.join(name).is_file() {
            continue;
        }
        if let Some(src) = &source {
            let p = dir.join(src).join(name);
            if p.is_file() && (name.starts_with("LICENSE") || check_asset(&p, name).is_ok()) {
                copies.push((p, *name));
            }
        }
    }
    let mut have: Vec<String> = if folder.is_dir() { folder_assets(&folder, &id) } else { Vec::new() };
    have.extend(copies.iter().filter(|(_, n)| ASSETS.iter().any(|a| a.0 == *n)).map(|(_, n)| n.to_string()));
    let theme = parse_with_assets(&id, &text, have).map_err(EditError::Bad)?;
    if needs_folder {
        std::fs::create_dir_all(&folder).map_err(io)?;
        for (from, name) in &copies {
            std::fs::copy(from, folder.join(name)).map_err(io)?;
        }
        std::fs::write(folder.join("theme.toml"), &text).map_err(io)?;
        let single = dir.join(format!("{id}.toml"));
        if single.is_file() {
            std::fs::remove_file(single).map_err(io)?; // it became a folder theme
        }
    } else {
        std::fs::write(dir.join(format!("{id}.toml")), &text).map_err(io)?;
    }
    Ok(theme)
}

/// Remove a theme made in the app (its file or folder).
pub fn delete(dir: &Path, id: &str) -> Result<(), EditError> {
    if !is_custom(id) {
        return Err(EditError::Bundled);
    }
    let folder = dir.join(id);
    let single = dir.join(format!("{id}.toml"));
    if folder.join("theme.toml").is_file() {
        std::fs::remove_dir_all(folder).map_err(io)
    } else if single.is_file() {
        std::fs::remove_file(single).map_err(io)
    } else {
        Err(EditError::NotFound)
    }
}

/// Upload a wallpaper for a theme made in the app; the theme then uses it as its background.
pub fn set_wallpaper(dir: &Path, id: &str, data: &[u8], content_type: &str) -> Result<Theme, EditError> {
    if !is_custom(id) {
        return Err(EditError::Bundled);
    }
    let ext = match content_type.split(';').next().unwrap_or("").trim() {
        "image/webp" => "webp",
        "image/jpeg" => "jpg",
        "image/png" => "png",
        "image/avif" => "avif",
        _ => return Err(EditError::Bad("a WebP, JPEG, PNG or AVIF image".into())),
    };
    let name = format!("wallpaper.{ext}");
    if data.len() as u64 > 8 << 20 {
        return Err(EditError::Bad("the image is larger than 8 MB".into()));
    }
    if !magic_ok(&name, &data[..data.len().min(16)]) {
        return Err(EditError::Bad(format!("that isn't a {ext} image")));
    }
    let folder = dir.join(id);
    let single = dir.join(format!("{id}.toml"));
    let text = if folder.join("theme.toml").is_file() {
        std::fs::read_to_string(folder.join("theme.toml")).map_err(io)?
    } else if single.is_file() {
        std::fs::read_to_string(&single).map_err(io)?
    } else {
        return Err(EditError::NotFound);
    };
    let mut t: toml::Table = toml::from_str(&text).map_err(|e| EditError::Bad(e.to_string()))?;
    let bg = t.entry("background").or_insert_with(|| Value::Table(toml::Table::new()));
    if let Value::Table(bg) = bg {
        bg.insert("style".into(), Value::String("image".into()));
        bg.insert("image".into(), Value::String(name.clone()));
    }
    let new_text = toml::to_string(&t).map_err(|e| EditError::Bad(e.to_string()))?;
    std::fs::create_dir_all(&folder).map_err(io)?;
    for a in ASSETS.iter().filter(|a| a.0.starts_with("wallpaper.") && a.0 != name) {
        let _ = std::fs::remove_file(folder.join(a.0)); // the old wallpaper
    }
    std::fs::write(folder.join(&name), data).map_err(io)?;
    std::fs::write(folder.join("theme.toml"), &new_text).map_err(io)?;
    if single.is_file() {
        std::fs::remove_file(single).map_err(io)?;
    }
    parse_with_assets(id, &new_text, folder_assets(&folder, id)).map_err(EditError::Bad)
}

/// A theme's TOML text (for downloading), bundled or not.
pub fn export(dir: &Path, id: &str) -> Option<String> {
    if !valid_theme_id(id) {
        return None;
    }
    std::fs::read_to_string(dir.join(id).join("theme.toml")).or_else(|_| std::fs::read_to_string(dir.join(format!("{id}.toml")))).ok()
}

/// Add a theme from a `.toml` file (as a theme made in the app). Themes that need a folder
/// (wallpaper, fonts, own icons) can't come as a single file.
pub fn import(dir: &Path, text: &str) -> Result<Theme, EditError> {
    if text.len() > 64 << 10 {
        return Err(EditError::Bad("larger than 64 KB".into()));
    }
    let probe = parse("custom-import", text).map_err(|e| EditError::Bad(format!("not a valid theme: {e}")))?;
    let id = new_custom_id(dir, &probe.name);
    let theme = parse(&id, text).map_err(EditError::Bad)?;
    std::fs::write(dir.join(format!("{id}.toml")), text).map_err(io)?;
    Ok(theme)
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
        let t = parse_with_assets(
            "x",
            &format!(
                "{BASE}[shape]\nradius = 14\nfont-scale = 0.95\ndensity = \"compact\"\nfont = \"condensed\"\nunknown = 1\n\
                 [surface]\nstyle = \"glass\"\nblur = 18.5\n[background]\nstyle = \"image\"\nimage = \"wallpaper.webp\"\n\
                 [cards]\nstyle = \"vinyl\"\nreflection = true\n[icons]\nset = \"hearth-thin\"\n[future]\nx = 1\n"
            ),
            vec!["wallpaper.webp".into()],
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
                 [variants.paper]\nname = \"Paper\"\nvariant = \"light\"\ncolors = {{ bg = \"#fff\" }}\nlayout-preset = \"cover-wall\"\n"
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
        assert_eq!((c.layout_preset.as_deref(), p.layout_preset.as_deref()), (None, Some("cover-wall")), "layout suggestion per variant");

        for bad in [
            "[variants.x]\nshape = { radius = 4 }",               // no name
            "[variants.X]\nname = \"Upper\"",                      // bad id
            "[variants.\"a:b\"]\nname = \"Colon\"",                // bad id
            "[variants.x]\nname = \"X\"\nshape = { radius = 99 }", // validated like the base
            "[variants.x]\nname = \"X\"\ncolors = { bg = \"url(x)\" }",
            "[variants.x]\nname = \"X\"\nlayout-preset = \"fancy\"",
        ] {
            assert!(parse("x", &format!("{BASE}{bad}\n")).is_err(), "{bad}");
        }
    }

    #[test]
    fn bundled_themes_parse() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("themes");
        let files = std::fs::read_dir(&dir).unwrap().flatten().filter(|e| e.path().extension().is_some_and(|x| x == "toml") || e.path().join("theme.toml").is_file()).count();
        let themes = list(&dir);
        assert_eq!(themes.len(), files, "every bundled theme is valid");
        let neon = themes.iter().find(|t| t.id == "neon-tokyo").expect("Neon Tokyo");
        assert!(neon.look.is_empty(), "the Neon Tokyo base keeps today's look");
        assert!(neon.variants.len() >= 2, "Neon Tokyo shows off the theme options as variants");
    }

    #[test]
    fn editing_custom_themes() {
        let dir = std::env::temp_dir().join(format!("hearth-themes-edit-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("neon")).unwrap();
        std::fs::write(dir.join("nord.toml"), BASE).unwrap();
        std::fs::write(dir.join("neon/theme.toml"), format!("{BASE}[variants.night]\nname = \"Night\"\nbackground = {{ style = \"image\", image = \"wallpaper.png\" }}\nshape = {{ heading-font = \"file\" }}\n")).unwrap();
        std::fs::write(dir.join("neon/wallpaper.png"), b"\x89PNG\r\n\x1a\n....").unwrap();
        std::fs::write(dir.join("neon/font.woff2"), b"wOF2....").unwrap();
        std::fs::write(dir.join("neon/LICENSE-font.txt"), b"OFL").unwrap();
        let colors: BTreeMap<String, String> = [("bg", "#101010"), ("bg-raised", "#202020"), ("text", "#eeeeee"), ("accent", "#ff3cac"), ("bogus", "#000")].into_iter().map(|(a, b)| (a.into(), b.into())).collect();
        let look = |v: serde_json::Value| serde_json::from_value::<BTreeMap<String, serde_json::Map<String, Json>>>(v).unwrap();

        // new theme
        let req = SaveRequest { name: "My Look!".into(), colors: colors.clone(), look: look(serde_json::json!({ "shape": { "radius": 12, "font-scale": 1.05 }, "cards": { "style": "vinyl" }, "nope": { "x": 1 } })), ..Default::default() };
        let t = save(&dir, &req).unwrap();
        assert_eq!((t.id.as_str(), t.custom, t.author.as_deref()), ("custom-my-look", true, Some("Made in Hearth")));
        assert_eq!(t.look["shape"]["radius"], serde_json::json!(12.0));
        assert!(!t.colors.contains_key("bogus"));
        assert!(dir.join("custom-my-look.toml").is_file());
        assert_eq!(save(&dir, &req).unwrap().id, "custom-my-look-2", "a second one gets its own id");
        // overwrite, bundled refused, bad values refused
        let t = save(&dir, &SaveRequest { id: Some("custom-my-look".into()), name: "Renamed".into(), colors: colors.clone(), ..Default::default() }).unwrap();
        assert_eq!((t.id.as_str(), t.name.as_str()), ("custom-my-look", "Renamed"));
        assert_eq!(save(&dir, &SaveRequest { id: Some("nord".into()), name: "X".into(), colors: colors.clone(), ..Default::default() }).unwrap_err(), EditError::Bundled);
        assert_eq!(save(&dir, &SaveRequest { id: Some("custom-nope".into()), name: "X".into(), colors: colors.clone(), ..Default::default() }).unwrap_err(), EditError::NotFound);
        let mut evil = colors.clone();
        evil.insert("bg".into(), "url(//evil.example/x)".into());
        assert!(matches!(save(&dir, &SaveRequest { name: "E".into(), colors: evil, ..Default::default() }), Err(EditError::Bad(_))));
        assert!(matches!(save(&dir, &SaveRequest { name: "E".into(), colors: colors.clone(), look: look(serde_json::json!({ "shape": { "radius": 99 } })), ..Default::default() }), Err(EditError::Bad(_))));
        assert!(matches!(save(&dir, &SaveRequest { name: " ".into(), colors: colors.clone(), ..Default::default() }), Err(EditError::Bad(_))));
        assert!(!dir.join("custom-e.toml").exists(), "nothing written for refused themes");

        // save a copy of a folder theme's variant: its assets come along
        let neon = list(&dir).into_iter().find(|t| t.id == "neon").unwrap();
        let night = &neon.variants[0];
        let req = SaveRequest {
            name: "Night copy".into(), colors: night.colors.clone(),
            look: night.look.iter().map(|(k, v)| (k.clone(), v.clone().into_iter().collect())).collect(),
            from: Some(night.id.clone()), ..Default::default()
        };
        let c = save(&dir, &req).unwrap();
        assert_eq!(c.id, "custom-night-copy");
        assert_eq!(c.assets, vec!["wallpaper.png", "font.woff2"]);
        assert!(dir.join("custom-night-copy/LICENSE-font.txt").is_file(), "the font's licence goes with it");
        assert!(save(&dir, &SaveRequest { from: None, ..req }).is_err(), "without a source the wallpaper is missing");

        // wallpaper upload turns a single-file theme into a folder theme using it
        assert!(matches!(set_wallpaper(&dir, "custom-my-look", b"<svg/>", "image/png"), Err(EditError::Bad(_))));
        assert!(matches!(set_wallpaper(&dir, "custom-my-look", b"x", "text/html"), Err(EditError::Bad(_))));
        assert_eq!(set_wallpaper(&dir, "nord", b"\x89PNG\r\n\x1a\n", "image/png").unwrap_err(), EditError::Bundled);
        let w = set_wallpaper(&dir, "custom-my-look", b"\xFF\xD8\xFF\xE0....", "image/jpeg").unwrap();
        assert_eq!((w.assets.clone(), w.look["background"]["image"].as_str()), (vec!["wallpaper.jpg".to_string()], Some("wallpaper.jpg")));
        assert!(!dir.join("custom-my-look.toml").exists() && dir.join("custom-my-look/theme.toml").is_file());
        let w = set_wallpaper(&dir, "custom-my-look", b"\x89PNG\r\n\x1a\n..", "image/png").unwrap();
        assert_eq!(w.assets, vec!["wallpaper.png"], "the old wallpaper is replaced");
        assert_eq!(w.name, "Renamed", "the rest of the theme stays");

        // export, import, delete
        assert!(export(&dir, "nord").unwrap().contains("[colors]"));
        assert!(export(&dir, "../x").is_none());
        let imp = import(&dir, &export(&dir, "nord").unwrap()).unwrap();
        assert_eq!(imp.id, "custom-x");
        assert!(import(&dir, "name = \"bad\"").is_err());
        assert!(import(&dir, &std::fs::read_to_string(dir.join("neon/theme.toml")).unwrap()).is_err(), "folder themes need their files");
        assert_eq!(delete(&dir, "nord").unwrap_err(), EditError::Bundled);
        delete(&dir, "custom-my-look").unwrap();
        delete(&dir, "custom-x").unwrap();
        assert!(!dir.join("custom-my-look").exists() && !dir.join("custom-x.toml").exists());
        assert_eq!(delete(&dir, "custom-x").unwrap_err(), EditError::NotFound);
        assert!(dir.join("nord.toml").is_file() && dir.join("neon/theme.toml").is_file(), "bundled themes untouched");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn icon_sanitiser_keeps_shapes_only() {
        let evil = r##"<?xml version="1.0"?>
<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" onload="alert(1)">
  <style>svg{display:none}</style>
  <script>alert(1)</script>
  <defs><symbol id="i-play" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" onclick="x()" style="color:red">
    <path d="M5 5l14 7-14 7z" class="f1 soft" fill="url(#g)" stroke="javascript:alert(1)"/>
    <circle cx="12" cy="12" r="3" class="evil a1" transform="rotate(45 12 12)"/>
    <rect x="1" y="1" width="4" height="4" transform="url(x)"/>
    <use xlink:href="https://example.com/x.svg#a"/>
    <image href="https://example.com/a.png"/>
    <foreignObject><div xmlns="http://www.w3.org/1999/xhtml">hi</div></foreignObject>
    <a href="javascript:alert(1)"><path d="M0 0h1"/></a>
    <g opacity=".5"><line x1="0" y1="0" x2="24" y2="24" stroke="#ff3cac"/></g>
    text
  </symbol></defs>
  <symbol id="evil"><path d="M0 0"/></symbol>
  <symbol id="z-home" viewBox="0 0 24 24"><polyline points="3 12 12 3 21 12"/></symbol>
</svg>"##;
        let out = sanitize_icons(evil).unwrap();
        for bad in ["script", "style", "onload", "onclick", "alert", "url(", "javascript", "href", "image", "foreignObject", "<a", "<use", "evil", "div", "text", "rotate(45 12 12)\" class"] {
            assert!(!out.contains(bad), "{bad} left in: {out}");
        }
        for good in ["<symbol id=\"i-play\" viewBox=\"0 0 24 24\" fill=\"none\"", "d=\"M5 5l14 7-14 7z\" class=\"f1 soft\"", "transform=\"rotate(45 12 12)\"",
                     "<g opacity=\".5\"><line", "stroke=\"#ff3cac\"", "<symbol id=\"z-home\"", "points=\"3 12 12 3 21 12\""] {
            assert!(out.contains(good), "{good} missing in: {out}");
        }
        assert!(out.contains("<circle cx=\"12\" cy=\"12\" r=\"3\" transform"), "a class list with an unknown class is dropped, the shape kept: {out}");
        assert!(roxmltree::Document::parse(&out).is_ok(), "output is well-formed");

        assert!(sanitize_icons("<!DOCTYPE svg [<!ENTITY a \"aaaa\">]><svg xmlns=\"http://www.w3.org/2000/svg\"><symbol id=\"i-x\"><path d=\"M0 0\"/></symbol></svg>").is_err(), "DTDs refused");
        assert!(sanitize_icons("<html><symbol id=\"i-x\"/></html>").is_err(), "not SVG");
        assert!(sanitize_icons("<svg xmlns=\"http://www.w3.org/2000/svg\"><path d=\"M0 0\"/></svg>").is_err(), "no symbols");
        assert!(sanitize_icons(&format!("<svg>{}</svg>", " ".repeat(300 << 10))).is_err(), "size limit");
    }

    #[test]
    fn folder_themes_and_assets() {
        let dir = std::env::temp_dir().join(format!("hearth-themes-test-{}", std::process::id()));
        let t = dir.join("folder");
        std::fs::create_dir_all(&t).unwrap();
        std::fs::write(t.join("theme.toml"), format!("{BASE}[shape]\nheading-font = \"file\"\n[background]\nstyle = \"image\"\nimage = \"wallpaper.png\"\n")).unwrap();
        std::fs::write(t.join("wallpaper.png"), b"\x89PNG\r\n\x1a\n....").unwrap();
        std::fs::write(t.join("font.woff2"), b"wOF2....").unwrap();
        std::fs::write(t.join("font-bold.woff2"), b"<svg onload=alert(1)>").unwrap(); // wrong magic
        std::fs::write(t.join("notes.txt"), b"x").unwrap();
        // a folder theme whose asset is missing is skipped
        let m = dir.join("missing");
        std::fs::create_dir_all(&m).unwrap();
        std::fs::write(m.join("theme.toml"), format!("{BASE}[background]\nimage = \"wallpaper.jpg\"\n")).unwrap();
        // a single-file theme can't reference assets
        std::fs::write(dir.join("single.toml"), format!("{BASE}[shape]\nfont = \"file\"\n")).unwrap();
        std::fs::create_dir_all(dir.join("not-a-theme")).unwrap();

        let themes = list(&dir);
        assert_eq!(themes.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(), vec!["folder"]);
        assert_eq!(themes[0].assets, vec!["wallpaper.png", "font.woff2"], "bad magic and unknown files are left out");

        let (data, ctype, etag) = asset(&dir, "folder", "wallpaper.png").unwrap();
        assert_eq!((ctype, data.len()), ("image/png", 12));
        assert!(etag.starts_with('"'));
        assert_eq!(asset(&dir, "folder", "font.woff2").unwrap().1, "font/woff2");
        for (id, name) in [("folder", "font-bold.woff2"), ("folder", "notes.txt"), ("folder", "theme.toml"), ("folder", "../single.toml"),
                           ("..", "folder/wallpaper.png"), ("missing", "wallpaper.jpg"), ("single", "wallpaper.png"), ("nope", "font.woff2")] {
            assert!(asset(&dir, id, name).is_none(), "{id}/{name}");
        }
        // size limit
        std::fs::write(t.join("font.woff2"), [b"wOF2".as_slice(), &vec![0u8; (1 << 20) + 1]].concat()).unwrap();
        assert!(asset(&dir, "folder", "font.woff2").is_none(), "over 1 MB");
        assert!(list(&dir).is_empty(), "heading-font = file now lacks a valid font");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
