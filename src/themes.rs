//! UI themes: TOML files in the themes folder, read on every request so new files show up
//! without a restart. See `themes/README.md` for the format.

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

/// Colour tokens a theme may set (CSS custom properties `--<name>` in the web client).
pub const TOKENS: &[&str] = &[
    "bg", "bg-raised", "bg-sunk", "bg-hover", "line", "text", "text-2", "text-3", "accent", "accent-2",
    "accent-ink", "accent-soft", "danger", "ok", "shadow", "sp-lossless", "sp-enhanced", "sp-high", "sp-low",
];
/// Tokens a theme must define; the rest have sensible derivations in the client.
const REQUIRED: &[&str] = &["bg", "bg-raised", "text", "accent"];

#[derive(Debug, Deserialize)]
struct ThemeFile {
    name: String,
    #[serde(default)]
    author: Option<String>,
    #[serde(default = "default_variant")]
    variant: String,
    colors: BTreeMap<String, String>,
}

fn default_variant() -> String {
    "dark".into()
}

#[derive(Debug, Clone, Serialize)]
pub struct Theme {
    pub id: String,
    pub name: String,
    pub author: Option<String>,
    /// "dark" or "light": sets the browser's colour scheme (form controls, scrollbars).
    pub variant: String,
    pub colors: BTreeMap<String, String>,
}

/// Only allow plain colour syntax so a theme file can't smuggle anything else into CSS.
fn safe_value(v: &str) -> bool {
    !v.is_empty() && v.len() <= 120 && v.chars().all(|c| c.is_ascii_alphanumeric() || " #(),.%-/".contains(c))
}

pub fn parse(id: &str, text: &str) -> Result<Theme, String> {
    let f: ThemeFile = toml::from_str(text).map_err(|e| e.to_string())?;
    let mut colors = BTreeMap::new();
    for (k, v) in f.colors {
        if !TOKENS.contains(&k.as_str()) {
            continue; // unknown tokens are ignored (forward compatible)
        }
        if !safe_value(&v) {
            return Err(format!("colour `{k}` has an unsupported value"));
        }
        colors.insert(k, v);
    }
    if let Some(missing) = REQUIRED.iter().find(|k| !colors.contains_key(**k)) {
        return Err(format!("missing required colour `{missing}`"));
    }
    let variant = if f.variant == "light" { "light" } else { "dark" }.to_string();
    Ok(Theme { id: id.to_string(), name: f.name, author: f.author, variant, colors })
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

    #[test]
    fn parses_and_validates() {
        let t = parse("x", "name = \"X\"\nvariant = \"light\"\n[colors]\nbg = \"#fff\"\nbg-raised = \"#eee\"\ntext = \"#111\"\naccent = \"rgb(10, 20, 30)\"\nbogus = \"#000\"\n").unwrap();
        assert_eq!(t.variant, "light");
        assert!(!t.colors.contains_key("bogus"));
        assert!(parse("y", "name = \"Y\"\n[colors]\nbg = \"#000\"\n").unwrap_err().contains("missing"));
        let evil = "name = \"E\"\n[colors]\nbg = \"#000;}body{display:none\"\nbg-raised = \"#111\"\ntext = \"#fff\"\naccent = \"#f00\"\n";
        assert!(parse("e", evil).is_err());
    }
}
