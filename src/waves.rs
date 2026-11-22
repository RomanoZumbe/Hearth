//! Wave themes: how the wave bar (seek bar) looks, in Now Playing and in the player bar. TOML
//! files in `<themes>/waves/`, read on every request like UI themes. See `themes/README.md`
//! for the format.
//!
//! A wave theme sets a shape (`[shape]`: renderer, bar sizes, line), colours (`[colors]`:
//! UI theme tokens or plain colours, so by default it follows the UI theme) and effects
//! (`[effects]`: glow, playhead, music-driven ones). Every key is typed and checked; unknown
//! keys are refused with their name, so a typo doesn't silently do nothing. Variants
//! (`[variants.<id>]`) override parts and are listed as `<wave>:<variant>`.
//!
//! A wave theme is `waves/<id>.toml` or a folder `waves/<id>/wave.toml` with an optional
//! `sprite.png` (particle shape for sparks), served by `GET /api/waves/<id>/sprite.png`.

use std::path::{Path, PathBuf};

use serde::Serialize;
use toml::Value;

use crate::themefile::{self, Kind::*, Sections};

/// Colour tokens a wave theme may use instead of a colour. `cover` is the cover colour in Now
/// Playing (the accent elsewhere).
pub const COLOR_TOKENS: &[&str] = &["accent", "accent-2", "text", "text-2", "text-3", "line", "bg", "cover"];
/// Renderers: how the values are drawn.
pub const RENDERERS: &[&str] = &["bars", "mirror-bars", "blocks", "dots", "line", "area", "ribbon"];

const SCHEMA: themefile::Schema = &[
    (
        "shape",
        &[
            ("renderer", Word(RENDERERS)),
            // the live wave's renderer, if different (the oscilloscope often looks best as a line)
            ("live-renderer", Word(RENDERERS)),
            ("bar-width", Num(1.0, 12.0)),
            ("gap", Num(0.0, 8.0)),
            ("radius", Num(0.0, 6.0)),
            ("height", Num(0.2, 1.0)),
            ("baseline", Word(&["center", "bottom"])),
            ("smooth", Num(0.0, 1.0)),
            ("line-width", Num(0.5, 6.0)),
            ("center-line", Word(&["none", "played", "full"])),
        ],
    ),
    (
        "colors",
        &[
            ("played", Color(COLOR_TOKENS)),
            ("played-2", Color(COLOR_TOKENS)),
            ("rest", Color(COLOR_TOKENS)),
            ("rest-opacity", Num(0.0, 1.0)),
            ("glow", Color(COLOR_TOKENS)),
            ("gradient", Word(&["none", "horizontal", "vertical", "brightness"])),
            // in Now Playing, `accent` means the cover colour (like `cover`); false keeps the accent
            ("cover", Bool),
        ],
    ),
    (
        "effects",
        &[
            ("glow", Num(0.0, 20.0)),
            ("playhead", Word(&["none", "line", "dot", "glow"])),
            ("bass-pulse", Num(0.0, 1.0)),
            ("sparks", Num(0.0, 1.0)),
            ("particle", Word(&["dot", "star", "sprite"])),
            ("trail", Num(0.0, 1.0)),
            ("shimmer", Num(0.0, 1.0)),
            ("reflection", Num(0.0, 1.0)),
        ],
    ),
];

/// Files a wave theme folder may contain: name, content type, size limit.
pub const ASSETS: &[(&str, &str, u64)] = &[("sprite.png", "image/png", 512 << 10)];

#[derive(Debug, Clone, Serialize)]
pub struct Wave {
    pub id: String,
    pub name: String,
    pub author: Option<String>,
    /// `shape`, `colors` and `effects`, only the keys the file sets (the web app fills in the
    /// defaults).
    pub look: Sections,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub assets: Vec<String>,
    /// Made in the app (`custom-…`): can be changed and removed there.
    pub custom: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub variants: Vec<WaveVariant>,
}

#[derive(Debug, Clone, Serialize)]
pub struct WaveVariant {
    /// `<wave id>:<variant id>`
    pub id: String,
    pub name: String,
    pub look: Sections,
}

/// Where wave themes live: `<themes>/waves`.
pub fn dir(themes_dir: &Path) -> PathBuf {
    themes_dir.join("waves")
}

fn check_refs(look: &Sections, assets: &[String], what: &str) -> Result<(), String> {
    let particle = look.get("effects").and_then(|e| e.get("particle")).and_then(|p| p.as_str());
    if particle == Some("sprite") && !assets.iter().any(|a| a == "sprite.png") {
        return Err(format!("{what}effects.particle = \"sprite\" needs sprite.png in the wave theme's folder"));
    }
    Ok(())
}

/// Keys a wave theme file may have at the top level.
const TOP: &[&str] = &["name", "author", "format", "shape", "colors", "effects", "variants"];

pub fn parse(id: &str, text: &str) -> Result<Wave, String> {
    parse_with_assets(id, text, Vec::new())
}

pub fn parse_with_assets(id: &str, text: &str, assets: Vec<String>) -> Result<Wave, String> {
    let t: toml::Table = toml::from_str(text).map_err(|e| e.to_string())?;
    if let Some(k) = t.keys().find(|k| !TOP.contains(&k.as_str())) {
        return Err(format!("`{k}` isn't part of a wave theme (known: {})", TOP.join(", ")));
    }
    match t.get("format") {
        None => {}
        Some(Value::Integer(1)) => {}
        Some(_) => return Err("`format` must be 1 (this Hearth reads format 1)".into()),
    }
    let name = t.get("name").and_then(Value::as_str).ok_or("missing `name`")?;
    let name = themefile::clean_name(name).map_err(|e| format!("`name`: {e}"))?;
    let author = t.get("author").and_then(Value::as_str).map(|a| a.chars().take(80).collect());
    let look = themefile::sections(&t, SCHEMA, "", true)?;
    check_refs(&look, &assets, "")?;
    let mut variants = Vec::new();
    if let Some(v) = t.get("variants") {
        for (vid, vt) in themefile::table(v, "variants")? {
            if !themefile::valid_variant_id(vid) {
                return Err(format!("variant id `{vid}`: use lowercase letters, digits and dashes"));
            }
            let what = format!("variants.{vid}.");
            let vt = themefile::table(vt, &what)?;
            if let Some(k) = vt.keys().find(|k| !["name", "shape", "colors", "effects"].contains(&k.as_str())) {
                return Err(format!("`{what}{k}` isn't part of a variant (name, shape, colors, effects)"));
            }
            let vname = vt.get("name").and_then(Value::as_str).ok_or_else(|| format!("variant `{vid}` needs a `name`"))?;
            let mut vlook = look.clone();
            for (section, vals) in themefile::sections(vt, SCHEMA, &what, true)? {
                vlook.entry(section).or_default().extend(vals);
            }
            check_refs(&vlook, &assets, &what)?;
            variants.push(WaveVariant { id: format!("{id}:{vid}"), name: themefile::clean_name(vname)?, look: vlook });
        }
    }
    Ok(Wave { id: id.to_string(), name, author, look, assets, custom: is_custom(id), variants })
}

fn folder_assets(path: &Path, id: &str) -> Vec<String> {
    ASSETS
        .iter()
        .filter(|a| path.join(a.0).exists())
        .filter_map(|a| match themefile::check_asset_file(&path.join(a.0), a.0, ASSETS) {
            Ok(_) => Some(a.0.to_string()),
            Err(err) => {
                tracing::warn!("wave theme {id}: {err}");
                None
            }
        })
        .collect()
}

/// All valid wave themes (files and folders), sorted by name; invalid ones are skipped with
/// a warning. Hearth's own comes first.
pub fn list(themes_dir: &Path) -> Vec<Wave> {
    let dir = dir(themes_dir);
    let Ok(entries) = std::fs::read_dir(&dir) else { return Vec::new() };
    let mut out: Vec<Wave> = entries
        .flatten()
        .filter_map(|e| {
            let path = e.path();
            let (id, file, assets) = if path.is_dir() {
                let id = path.file_name()?.to_string_lossy().into_owned();
                let file = path.join("wave.toml");
                if !file.is_file() || !themefile::valid_id(&id) {
                    return None;
                }
                let assets = folder_assets(&path, &id);
                (id, file, assets)
            } else if path.extension().is_some_and(|x| x == "toml") {
                let id = path.file_stem()?.to_string_lossy().into_owned();
                if !themefile::valid_id(&id) {
                    return None;
                }
                (id, path.clone(), Vec::new())
            } else {
                return None;
            };
            let text = std::fs::read_to_string(&file).ok()?;
            match parse_with_assets(&id, &text, assets) {
                Ok(w) => Some(w),
                Err(err) => {
                    tracing::warn!("wave theme {}: {err}", file.display());
                    None
                }
            }
        })
        .collect();
    out.sort_by(|a, b| (a.id != "hearth", a.name.to_lowercase()).cmp(&(b.id != "hearth", b.name.to_lowercase())));
    out
}

/// A folder wave theme's asset: (bytes, content type, ETag).
pub fn asset(themes_dir: &Path, id: &str, name: &str) -> Option<(Vec<u8>, &'static str, String)> {
    let dir = dir(themes_dir);
    if !themefile::valid_id(id) || !dir.join(id).join("wave.toml").is_file() {
        return None;
    }
    let path = dir.join(id).join(name);
    let ctype = themefile::check_asset_file(&path, name, ASSETS).ok()?; // the name must be in ASSETS
    let meta = std::fs::metadata(&path).ok()?;
    let mtime = meta.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs();
    Some((std::fs::read(&path).ok()?, ctype, format!("\"{:x}-{:x}\"", meta.len(), mtime)))
}

// ---------- editing (wave themes made in the app) ----------
// Only `custom-…` wave themes can be written or removed; files are always written from
// checked values, never copied from the request.

pub use crate::themes::{EditError, CUSTOM_PREFIX};

pub fn is_custom(id: &str) -> bool {
    id.len() > CUSTOM_PREFIX.len() && id.starts_with(CUSTOM_PREFIX) && themefile::valid_id(id)
}

/// What the editor sends.
#[derive(Debug, Default, serde::Deserialize)]
pub struct SaveRequest {
    /// An existing custom wave theme to overwrite; none = a new one.
    #[serde(default)]
    pub id: Option<String>,
    pub name: String,
    /// `shape`, `colors`, `effects` (same keys as the file).
    #[serde(default)]
    pub look: std::collections::BTreeMap<String, serde_json::Map<String, serde_json::Value>>,
}

fn io(e: std::io::Error) -> EditError {
    EditError::Io(format!("couldn't write to the wave themes folder: {e}"))
}

fn exists(dir: &Path, id: &str) -> bool {
    dir.join(format!("{id}.toml")).is_file() || dir.join(id).join("wave.toml").is_file()
}

fn build_toml(req: &SaveRequest) -> Result<String, EditError> {
    let name = themefile::clean_name(&req.name).map_err(EditError::Bad)?;
    let mut t = toml::Table::new();
    t.insert("name".into(), Value::String(name));
    t.insert("author".into(), Value::String("Made in Hearth".into()));
    t.insert("format".into(), Value::Integer(1));
    for (section, keys) in SCHEMA {
        let Some(vals) = req.look.get(*section) else { continue };
        if let Some(k) = vals.keys().find(|k| !keys.iter().any(|(n, _)| n == k)) {
            return Err(EditError::Bad(format!("`{section}.{k}` isn't a known setting")));
        }
        let sec = themefile::to_toml(vals, keys);
        if !sec.is_empty() {
            t.insert(section.to_string(), Value::Table(sec));
        }
    }
    toml::to_string(&t).map_err(|e| EditError::Bad(e.to_string()))
}

/// Create or overwrite a wave theme made in the app.
pub fn save(themes_dir: &Path, req: &SaveRequest) -> Result<Wave, EditError> {
    let dir = dir(themes_dir);
    let id = match &req.id {
        Some(id) if !is_custom(id) => return Err(EditError::Bundled),
        Some(id) if !exists(&dir, id) => return Err(EditError::NotFound),
        Some(id) => id.clone(),
        None => themefile::new_custom_id(CUSTOM_PREFIX, &req.name, "wave", |id| dir.join(id).exists() || dir.join(format!("{id}.toml")).exists()),
    };
    let text = build_toml(req)?;
    let folder = dir.join(&id);
    let assets = if folder.is_dir() { folder_assets(&folder, &id) } else { Vec::new() };
    let wave = parse_with_assets(&id, &text, assets).map_err(EditError::Bad)?;
    std::fs::create_dir_all(&dir).map_err(io)?;
    if folder.join("wave.toml").is_file() {
        std::fs::write(folder.join("wave.toml"), &text).map_err(io)?;
    } else {
        std::fs::write(dir.join(format!("{id}.toml")), &text).map_err(io)?;
    }
    Ok(wave)
}

/// Remove a wave theme made in the app.
pub fn delete(themes_dir: &Path, id: &str) -> Result<(), EditError> {
    if !is_custom(id) {
        return Err(EditError::Bundled);
    }
    let dir = dir(themes_dir);
    let (folder, single) = (dir.join(id), dir.join(format!("{id}.toml")));
    if folder.join("wave.toml").is_file() {
        std::fs::remove_dir_all(folder).map_err(io)
    } else if single.is_file() {
        std::fs::remove_file(single).map_err(io)
    } else {
        Err(EditError::NotFound)
    }
}

/// A wave theme's TOML text (bundled or not).
pub fn export(themes_dir: &Path, id: &str) -> Option<String> {
    if !themefile::valid_id(id) {
        return None;
    }
    let dir = dir(themes_dir);
    std::fs::read_to_string(dir.join(id).join("wave.toml")).or_else(|_| std::fs::read_to_string(dir.join(format!("{id}.toml")))).ok()
}

/// Add a wave theme from a `.toml` file (as one made in the app; no assets).
pub fn import(themes_dir: &Path, text: &str) -> Result<Wave, EditError> {
    if text.len() > 32 << 10 {
        return Err(EditError::Bad("larger than 32 KB".into()));
    }
    let probe = parse("custom-import", text).map_err(|e| EditError::Bad(format!("not a valid wave theme: {e}")))?;
    let dir = dir(themes_dir);
    let id = themefile::new_custom_id(CUSTOM_PREFIX, &probe.name, "wave", |id| dir.join(id).exists() || dir.join(format!("{id}.toml")).exists());
    let wave = parse(&id, text).map_err(EditError::Bad)?;
    std::fs::create_dir_all(&dir).map_err(io)?;
    std::fs::write(dir.join(format!("{id}.toml")), text).map_err(io)?;
    Ok(wave)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FULL: &str = r##"
name = "Test Wave"
author = "Me"
format = 1
[shape]
renderer = "mirror-bars"
live-renderer = "line"
bar-width = 2
gap = 1
radius = 1
height = 0.92
center-line = "none"
[colors]
played = "accent"
played-2 = "#ff3cac"
rest = "rgba(255, 255, 255, 0.3)"
rest-opacity = 0.55
gradient = "brightness"
cover = true
[effects]
glow = 6
playhead = "glow"
sparks = 0.3
[variants.soft]
name = "Soft"
effects = { glow = 2, sparks = 0 }
"##;

    #[test]
    fn parses_typed_sections_and_variants() {
        let w = parse("test", FULL).unwrap();
        assert_eq!((w.name.as_str(), w.author.as_deref()), ("Test Wave", Some("Me")));
        assert_eq!(w.look["shape"]["renderer"], "mirror-bars");
        assert_eq!(w.look["colors"]["played-2"], "#ff3cac");
        assert_eq!(w.look["effects"]["glow"], 6.0);
        let v = &w.variants[0];
        assert_eq!((v.id.as_str(), v.name.as_str()), ("test:soft", "Soft"));
        assert_eq!(v.look["effects"]["glow"], 2.0);
        assert_eq!(v.look["effects"]["playhead"], "glow", "variants keep the base's other keys");
        assert_eq!(v.look["shape"]["renderer"], "mirror-bars");
    }

    #[test]
    fn refuses_bad_values_with_their_name() {
        let base = "name = \"W\"\n";
        let cases = [
            ("[shape]\nrenderer = \"spiral\"", "shape.renderer"),
            ("[shape]\nbar-width = 40", "shape.bar-width"),
            ("[shape]\nbarwidth = 2", "shape.barwidth"),
            ("[colors]\nplayed = \"url(//evil/x)\"", "colors.played"),
            ("[colors]\nplayed = \"var(--accent)\"", "colors.played"),
            ("[colors]\nplayed = \"red; background: url(x)\"", "colors.played"),
            ("[effects]\nsparks = 2", "effects.sparks"),
            ("[effects]\nparticle = \"sprite\"", "sprite.png"),
            ("script = \"alert(1)\"", "script"),
            ("format = 2", "format"),
            ("[variants.Bad]\nname = \"x\"", "variant id"),
            ("[variants.ok]\nname = \"x\"\n[variants.ok.shape]\nheight = 3", "variants.ok.shape.height"),
        ];
        for (extra, want) in cases {
            let e = parse("w", &format!("{base}{extra}")).unwrap_err();
            assert!(e.contains(want), "{extra}: {e}");
        }
        assert!(parse("w", "[shape]\nrenderer = \"bars\"").unwrap_err().contains("name"));
    }

    #[test]
    fn bundled_wave_themes_parse() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("themes");
        let list = list(&dir);
        let ids: Vec<&str> = list.iter().map(|w| w.id.as_str()).collect();
        assert!(ids.first() == Some(&"hearth") && ids.contains(&"hearth-line"), "{ids:?}");
        for f in std::fs::read_dir(super::dir(&dir)).unwrap().flatten() {
            let p = f.path();
            if p.extension().is_some_and(|x| x == "toml") {
                parse("x", &std::fs::read_to_string(&p).unwrap()).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
            }
        }
    }

    #[test]
    fn editing_custom_wave_themes() {
        let root = std::env::temp_dir().join(format!("hearth-waves-{}", std::process::id()));
        std::fs::create_dir_all(dir(&root)).unwrap();
        let mut look = std::collections::BTreeMap::new();
        look.insert("shape".to_string(), serde_json::json!({ "renderer": "blocks", "gap": 2 }).as_object().unwrap().clone());
        let w = save(&root, &SaveRequest { id: None, name: "My LEDs".into(), look: look.clone() }).unwrap();
        assert_eq!(w.id, "custom-my-leds");
        assert!(list(&root).iter().any(|x| x.id == "custom-my-leds" && x.custom));
        assert!(matches!(save(&root, &SaveRequest { id: Some("hearth".into()), name: "X".into(), look: look.clone() }), Err(EditError::Bundled)));
        look.insert("shape".to_string(), serde_json::json!({ "renderer": "spiral" }).as_object().unwrap().clone());
        assert!(matches!(save(&root, &SaveRequest { id: Some(w.id.clone()), name: "My LEDs".into(), look }), Err(EditError::Bad(_))));
        let text = export(&root, &w.id).unwrap();
        let again = import(&root, &text).unwrap();
        assert_eq!(again.id, "custom-my-leds-2");
        assert!(matches!(delete(&root, "hearth"), Err(EditError::Bundled)));
        delete(&root, &w.id).unwrap();
        delete(&root, &again.id).unwrap();
        assert!(list(&root).is_empty());
        let _ = std::fs::remove_dir_all(root);
    }
}
