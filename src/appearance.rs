//! Appearance profiles: named sets of look preferences (theme or theme variant, seek bar style,
//! cover size; the layout later) stored on the server. Each browser follows one profile, or
//! none ("only this browser"), and changes reach every device on the profile right away
//! through the `appearance_changed` event. There's always a profile "default".
//!
//! Profile data is a small JSON object with known keys only, each checked here; unknown keys
//! are dropped. Themes are referred to by id and needn't exist (a client falls back when one
//! was removed).

use serde::Serialize;
use serde_json::{Map, Value};

use crate::settings::Settings;

pub const DEFAULT_ID: &str = "default";
const MAX_PROFILES: usize = 50;
const MAX_NAME: usize = 40;

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Profile {
    pub id: String,
    pub name: String,
    /// Known keys only: `theme` (theme id, `<theme>:<variant>`, or null = Hearth's own
    /// look), `seek_style`, `grid_size`, `icon_set`. A missing key means "not chosen yet".
    pub data: Map<String, Value>,
    /// ms since the epoch
    pub updated_at: i64,
}

#[derive(Debug, PartialEq)]
pub enum Error {
    Bad(String),
    NotFound,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Bad(m) => f.write_str(m),
            Error::NotFound => f.write_str("no such profile"),
        }
    }
}

fn bad<T>(m: impl Into<String>) -> Result<T, Error> {
    Err(Error::Bad(m.into()))
}

fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

/// A theme id as the themes module makes them: `<id>` or `<id>:<variant>`.
fn valid_theme_ref(s: &str) -> bool {
    let (theme, variant) = s.split_once(':').map_or((s, None), |(a, b)| (a, Some(b)));
    let theme_ok = !theme.is_empty() && theme.len() <= 64 && theme.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    let variant_ok = variant.is_none_or(|v| !v.is_empty() && v.len() <= 32 && v.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'));
    theme_ok && variant_ok
}

/// Check a data patch. `Some(None)` for a key means "remove it" (back to not chosen); the
/// theme's null is a real choice (Hearth's own look) and is kept.
fn check_patch(patch: &Map<String, Value>) -> Result<Vec<(String, Option<Value>)>, Error> {
    let mut out = Vec::new();
    for (k, v) in patch {
        let ok = match (k.as_str(), v) {
            ("theme", Value::Null) => Some(Some(Value::Null)),
            ("theme", Value::String(s)) if valid_theme_ref(s) => Some(Some(v.clone())),
            ("theme", _) => return bad("theme: a theme id like \"nord\" or \"neon-tokyo:glass\", or null"),
            ("seek_style", Value::String(s)) if ["waveform", "scope", "plain"].contains(&s.as_str()) => Some(Some(v.clone())),
            ("grid_size", Value::String(s)) if ["", "small", "medium", "large"].contains(&s.as_str()) => Some(Some(v.clone())),
            ("icon_set", Value::String(s)) if ["", "hearth", "hearth-bold", "hearth-thin", "lucide"].contains(&s.as_str()) => Some(Some(v.clone())),
            ("seek_style" | "grid_size" | "icon_set", Value::Null) => Some(None),
            ("icon_set", _) => return bad("icon_set: \"\" (from the theme), hearth, hearth-bold, hearth-thin or lucide"),
            ("seek_style", _) => return bad("seek_style: waveform, scope or plain"),
            ("grid_size", _) => return bad("grid_size: \"\", small, medium or large"),
            _ => None, // unknown keys are dropped (forward compatible)
        };
        if let Some(v) = ok {
            out.push((k.clone(), v));
        }
    }
    Ok(out)
}

fn clean_name(name: &str) -> Result<String, Error> {
    let n = name.trim();
    if n.is_empty() || n.chars().count() > MAX_NAME || n.chars().any(char::is_control) {
        return bad(format!("a name of 1 to {MAX_NAME} characters"));
    }
    Ok(n.to_string())
}

fn load(settings: &Settings) -> Vec<Profile> {
    settings
        .appearance_profiles()
        .into_iter()
        .map(|(id, name, data, updated_at)| Profile {
            id,
            name,
            data: serde_json::from_str::<Value>(&data).ok().and_then(|v| v.as_object().cloned()).unwrap_or_default(),
            updated_at,
        })
        .collect()
}

fn save(settings: &Settings, p: &Profile) -> Result<(), Error> {
    settings
        .put_appearance_profile(&p.id, &p.name, &Value::Object(p.data.clone()).to_string(), p.updated_at)
        .map_err(|e| Error::Bad(format!("saving: {e}")))
}

/// All profiles, "default" first (created on first use).
pub fn list(settings: &Settings) -> Vec<Profile> {
    let mut all = load(settings);
    if !all.iter().any(|p| p.id == DEFAULT_ID) {
        let p = Profile { id: DEFAULT_ID.into(), name: "Default".into(), data: Map::new(), updated_at: now_ms() };
        let _ = save(settings, &p);
        all.insert(0, p);
    }
    all.sort_by_key(|p| p.id != DEFAULT_ID);
    all
}

pub fn get(settings: &Settings, id: &str) -> Option<Profile> {
    list(settings).into_iter().find(|p| p.id == id)
}

/// A new profile named `name`, starting with a copy of profile `from` (or empty).
pub fn create(settings: &Settings, name: &str, from: Option<&str>) -> Result<Profile, Error> {
    let name = clean_name(name)?;
    let all = list(settings);
    if all.len() >= MAX_PROFILES {
        return bad(format!("at most {MAX_PROFILES} profiles"));
    }
    if all.iter().any(|p| p.name.to_lowercase() == name.to_lowercase()) {
        return bad(format!("there is already a profile called “{name}”"));
    }
    let data = match from {
        Some(f) => all.iter().find(|p| p.id == f).ok_or(Error::NotFound)?.data.clone(),
        None => Map::new(),
    };
    let mut slug: String = name.to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    slug = slug.split('-').filter(|s| !s.is_empty()).collect::<Vec<_>>().join("-");
    slug.truncate(32);
    if slug.is_empty() {
        slug = "profile".into();
    }
    let mut id = slug.clone();
    let mut n = 2;
    while all.iter().any(|p| p.id == id) {
        id = format!("{slug}-{n}");
        n += 1;
    }
    let p = Profile { id, name, data, updated_at: now_ms() };
    save(settings, &p)?;
    Ok(p)
}

/// Rename and/or change data keys (a patch: keys not mentioned stay as they are).
pub fn update(settings: &Settings, id: &str, name: Option<&str>, patch: Option<&Map<String, Value>>) -> Result<Profile, Error> {
    let all = list(settings);
    let mut p = all.iter().find(|p| p.id == id).cloned().ok_or(Error::NotFound)?;
    if let Some(n) = name {
        let n = clean_name(n)?;
        if all.iter().any(|o| o.id != id && o.name.to_lowercase() == n.to_lowercase()) {
            return bad(format!("there is already a profile called “{n}”"));
        }
        p.name = n;
    }
    if let Some(patch) = patch {
        for (k, v) in check_patch(patch)? {
            match v {
                Some(v) => p.data.insert(k, v),
                None => p.data.remove(&k),
            };
        }
    }
    p.updated_at = now_ms();
    save(settings, &p)?;
    Ok(p)
}

/// Remove a profile ("default" can't be removed).
pub fn delete(settings: &Settings, id: &str) -> Result<(), Error> {
    if id == DEFAULT_ID {
        return bad("the default profile can't be removed");
    }
    match settings.delete_appearance_profile(id) {
        Ok(true) => Ok(()),
        Ok(false) => Err(Error::NotFound),
        Err(e) => bad(format!("removing: {e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn obj(v: Value) -> Map<String, Value> {
        v.as_object().unwrap().clone()
    }

    #[test]
    fn default_exists_and_profiles_work() {
        let s = Settings::in_memory();
        let all = list(&s);
        assert_eq!((all.len(), all[0].id.as_str(), all[0].name.as_str()), (1, "default", "Default"));
        assert!(all[0].data.is_empty(), "nothing chosen yet");

        let d = update(&s, "default", None, Some(&obj(json!({ "theme": "neon-tokyo:glass", "seek_style": "scope", "bogus": 1 })))).unwrap();
        assert_eq!(d.data, obj(json!({ "theme": "neon-tokyo:glass", "seek_style": "scope" })), "unknown keys dropped");
        let d = update(&s, "default", None, Some(&obj(json!({ "grid_size": "large" })))).unwrap();
        assert_eq!(d.data.len(), 3, "a patch keeps the other keys");
        assert_eq!(update(&s, "default", None, Some(&obj(json!({ "icon_set": "lucide" })))).unwrap().data["icon_set"], "lucide");
        let d = update(&s, "default", None, Some(&obj(json!({ "icon_set": null })))).unwrap();
        let d = update(&s, "default", None, Some(&obj(json!({ "theme": null, "seek_style": null })))).unwrap();
        assert_eq!(d.data, obj(json!({ "theme": null, "grid_size": "large" })), "theme null = Hearth's look; null elsewhere = not chosen");

        let k = create(&s, "  Kitchen tablet ", Some("default")).unwrap();
        assert_eq!((k.id.as_str(), k.name.as_str()), ("kitchen-tablet", "Kitchen tablet"));
        assert_eq!(k.data, d.data, "copied from the source profile");
        let k2 = create(&s, "Kitchen-Tablet!", None).unwrap();
        assert_eq!(k2.id, "kitchen-tablet-2", "ids stay unique");
        assert!(k2.data.is_empty());
        assert_eq!(create(&s, "kitchen tablet", None).unwrap_err(), Error::Bad("there is already a profile called “kitchen tablet”".into()));
        assert_eq!(create(&s, "ÄÖÜ", None).unwrap().id, "profile", "names without ASCII letters still get an id");
        assert_eq!(list(&s).iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), vec!["default", "kitchen-tablet", "kitchen-tablet-2", "profile"]);

        assert_eq!(update(&s, "kitchen-tablet-2", Some("Phone"), None).unwrap().name, "Phone");
        assert!(update(&s, "kitchen-tablet-2", Some("Default"), None).is_err(), "names are unique");
        assert_eq!(update(&s, "nope", Some("X"), None).unwrap_err(), Error::NotFound);
        delete(&s, "kitchen-tablet-2").unwrap();
        assert_eq!(delete(&s, "kitchen-tablet-2").unwrap_err(), Error::NotFound);
        assert!(delete(&s, "default").is_err());
        assert_eq!(get(&s, "kitchen-tablet").unwrap().data["grid_size"], "large", "stored");
    }

    #[test]
    fn values_are_checked() {
        let s = Settings::in_memory();
        for bad_patch in [
            json!({ "theme": 3 }),
            json!({ "theme": "../etc" }),
            json!({ "theme": "neon-tokyo:Glass" }),
            json!({ "theme": "a:b:c" }),
            json!({ "theme": "<script>" }),
            json!({ "seek_style": "fancy" }),
            json!({ "grid_size": "huge" }),
            json!({ "grid_size": 2 }),
            json!({ "icon_set": "custom" }),
        ] {
            assert!(matches!(update(&s, "default", None, Some(&obj(bad_patch.clone()))), Err(Error::Bad(_))), "{bad_patch}");
        }
        for bad_name in ["", "   ", "a\nb", &"x".repeat(41)] {
            assert!(create(&s, bad_name, None).is_err(), "{bad_name:?}");
        }
        assert!(list(&s)[0].data.is_empty(), "nothing stored by refused patches");
    }
}
