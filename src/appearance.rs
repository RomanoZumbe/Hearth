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
    /// look), `wave` (the wave bar per place: `{"now": {"source": …}, "bar": {…}}`),
    /// `seek_style` (before places: one style for both), `grid_size`, `icon_set`, `layout`
    /// (what is shown where). A missing key means "not chosen yet".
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

/// Layout slots and their item ids (the web app's registry, `LAYOUT_SLOTS` in app.js).
const NAV: &[&str] = &["albums", "artists", "search", "radio", "inputs", "playlists", "tags", "history", "queue", "zones", "eq", "settings"];
const PLAYER: &[&str] = &["cover", "shuffle", "repeat", "signal", "zone", "volume"];
const CARD: &[&str] = &["title", "artist", "year", "tracks", "length"];
const TRACKS: &[&str] = &["num", "artist", "quality", "tags", "dur"];
const NOW: &[&str] = &["background", "glow", "quality", "waveform", "spectrum"];
/// The zone control in the player bar: its parts, styles and widths.
const ZONE: &[&str] = &["icon", "name", "chevron", "track", "pulse", "group", "volume"];
const ZONE_STYLES: &[&str] = &["button", "chips", "compact"];
const ZONE_WIDTHS: &[&str] = &["auto", "narrow", "wide"];
/// The zone panel (opened from the zone control): its parts and how it shows them.
const ZONE_PANEL: &[&str] = &["playing", "cover", "volume", "speakers", "actions", "all"];
/// The selected zone's actions in the panel.
const ZONE_ACTIONS: &[&str] = &["group", "transfer", "ungroup", "sleep", "edit", "eq"];
const START: &[&str] = &["albums", "artists", "search", "radio", "inputs", "playlists", "tags", "history", "queue", "zones", "now"];
pub const PRESETS: &[&str] = &["classic", "minimal", "power", "cover-wall"];

/// Ids from `allowed` in `v` (an array), in order, without duplicates; unknown ids are dropped.
fn id_list(v: &Value, allowed: &[&str], what: &str) -> Result<Vec<Value>, Error> {
    let arr = v.as_array().ok_or_else(|| Error::Bad(format!("layout.{what}: a list of ids")))?;
    let mut out: Vec<Value> = Vec::new();
    for x in arr {
        let id = x.as_str().ok_or_else(|| Error::Bad(format!("layout.{what}: a list of ids")))?;
        if allowed.contains(&id) && !out.iter().any(|o| o == id) {
            out.push(Value::from(id));
        }
    }
    Ok(out)
}

/// A layout object with known slots only, each checked. Settings can't be hidden from the
/// sidebar, and the phone bar holds at most 5 items.
fn check_layout(v: &Value) -> Result<Value, Error> {
    let o = v.as_object().ok_or_else(|| Error::Bad("layout: an object".into()))?;
    let mut out = Map::new();
    for (k, v) in o {
        let checked = match k.as_str() {
            "nav" => {
                let n = v.as_object().ok_or_else(|| Error::Bad("layout.nav: {order, hidden}".into()))?;
                let mut m = Map::new();
                if let Some(order) = n.get("order") {
                    m.insert("order".into(), Value::Array(id_list(order, NAV, "nav.order")?));
                }
                if let Some(hidden) = n.get("hidden") {
                    let h: Vec<Value> = id_list(hidden, NAV, "nav.hidden")?.into_iter().filter(|x| x != "settings").collect();
                    m.insert("hidden".into(), Value::Array(h));
                }
                Value::Object(m)
            }
            "nav.mobile" => {
                let l = id_list(v, NAV, "nav.mobile")?;
                if l.len() > 5 {
                    return bad("layout.nav.mobile: at most 5 items");
                }
                Value::Array(l)
            }
            "player" => Value::Array(id_list(v, PLAYER, "player")?),
            "card" => Value::Array(id_list(v, CARD, "card")?),
            "tracks" => Value::Array(id_list(v, TRACKS, "tracks")?),
            "now" => Value::Array(id_list(v, NOW, "now")?),
            "zone" => Value::Array(id_list(v, ZONE, "zone")?),
            "zone.style" | "zone.mobile" => match v.as_str() {
                Some(s) if ZONE_STYLES.contains(&s) => v.clone(),
                _ => return bad(format!("layout.{k}: one of {}", ZONE_STYLES.join(", "))),
            },
            "zone.width" => match v.as_str() {
                Some(s) if ZONE_WIDTHS.contains(&s) => v.clone(),
                _ => return bad(format!("layout.zone.width: one of {}", ZONE_WIDTHS.join(", "))),
            },
            "zonepanel" => Value::Array(id_list(v, ZONE_PANEL, "zonepanel")?),
            "zonepanel.actions" => Value::Array(id_list(v, ZONE_ACTIONS, "zonepanel.actions")?),
            "zonepanel.style" => match v.as_str() {
                Some("list" | "tiles" | "compact") => v.clone(),
                _ => return bad("layout.zonepanel.style: list, tiles or compact"),
            },
            "zonepanel.labels" => match v.as_str() {
                Some("both" | "icons" | "text") => v.clone(),
                _ => return bad("layout.zonepanel.labels: both, icons or text"),
            },
            "zonepanel.sort" => match v.as_str() {
                Some("name" | "playing") => v.clone(),
                _ => return bad("layout.zonepanel.sort: name or playing"),
            },
            "zonepanel.width" => match v.as_str() {
                Some("normal" | "wide") => v.clone(),
                _ => return bad("layout.zonepanel.width: normal or wide"),
            },
            "zonepanel.expand" => match v {
                Value::Bool(_) => v.clone(),
                _ => return bad("layout.zonepanel.expand: true or false"),
            },
            "zone.playing_only" => match v {
                Value::Bool(_) => v.clone(),
                _ => return bad("layout.zone.playing_only: true or false"),
            },
            "start" => match v.as_str() {
                Some(s) if START.contains(&s) => v.clone(),
                _ => return bad(format!("layout.start: one of {}", START.join(", "))),
            },
            "preset" => match v.as_str() {
                Some(s) if PRESETS.contains(&s) => v.clone(),
                _ => return bad(format!("layout.preset: one of {}", PRESETS.join(", "))),
            },
            _ => continue,
        };
        out.insert(k.clone(), checked);
    }
    Ok(Value::Object(out))
}

/// Wave bar sources per place.
pub const WAVE_PLACES: &[&str] = &["now", "bar"];
pub const WAVE_SOURCES: &[&str] = &["waveform", "live", "plain"];

/// The wave bar per place: `{"now": {"source": "live", "theme": "neon-glow"}, "bar": {…}}`.
/// Unknown places are refused; unknown keys inside a place are dropped (a later phase adds
/// colours).
fn check_wave(v: &Value) -> Result<Value, Error> {
    let Value::Object(places) = v else { return bad("wave: an object with places now and bar") };
    let mut out = Map::new();
    for (place, cfg) in places {
        if place == "colors" {
            out.insert("colors".into(), check_wave_colors(cfg)?);
            continue;
        }
        if !WAVE_PLACES.contains(&place.as_str()) {
            return bad(format!("wave: unknown place {place:?} (now or bar)"));
        }
        let Value::Object(cfg) = cfg else { return bad(format!("wave.{place}: an object like {{\"source\": \"waveform\"}}")) };
        let mut c = Map::new();
        match cfg.get("source") {
            Some(Value::String(s)) if WAVE_SOURCES.contains(&s.as_str()) => {
                c.insert("source".into(), Value::String(s.clone()));
            }
            None => {}
            _ => return bad(format!("wave.{place}.source: {}", WAVE_SOURCES.join(", "))),
        }
        match cfg.get("theme") {
            Some(Value::String(t)) if valid_theme_ref(t) => {
                c.insert("theme".into(), Value::String(t.clone()));
            }
            None | Some(Value::Null) => {}
            _ => return bad(format!("wave.{place}.theme: a wave theme id like \"hearth\" or \"neon-glow:soft\"")),
        }
        out.insert(place.clone(), Value::Object(c));
    }
    Ok(Value::Object(out))
}

/// Colour overrides per wave theme: `{"neon-glow": {"played": "#ff3cac", "rest-opacity": 0.4}}`.
fn check_wave_colors(v: &Value) -> Result<Value, Error> {
    const ROLES: &[&str] = &["played", "played-2", "rest", "glow"];
    let Value::Object(themes) = v else { return bad("wave.colors: an object of wave theme ids") };
    if themes.len() > 100 {
        return bad("wave.colors: at most 100 wave themes");
    }
    let mut out = Map::new();
    for (id, roles) in themes {
        if !crate::themes::valid_wave_ref(id) {
            return bad(format!("wave.colors: {id:?} isn't a wave theme id"));
        }
        let Value::Object(roles) = roles else { return bad(format!("wave.colors.{id}: an object of colours")) };
        let mut r = Map::new();
        for (role, c) in roles {
            match (role.as_str(), c) {
                (role, Value::String(col)) if ROLES.contains(&role) && (crate::themefile::safe_color(col) || crate::waves::COLOR_TOKENS.contains(&col.as_str())) => {
                    r.insert(role.into(), c.clone());
                }
                ("rest-opacity", Value::Number(n)) if n.as_f64().is_some_and(|f| (0.0..=1.0).contains(&f)) => {
                    r.insert("rest-opacity".into(), c.clone());
                }
                (role, _) => return bad(format!("wave.colors.{id}.{role}: a colour (#rrggbb, rgb(), hsl()) or, for rest-opacity, 0–1")),
            }
        }
        if !r.is_empty() {
            out.insert(id.clone(), Value::Object(r));
        }
    }
    Ok(Value::Object(out))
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
            ("np_colors", Value::String(s)) if ["cover", "theme"].contains(&s.as_str()) => Some(Some(v.clone())),
            ("np_colors", Value::Null) => Some(None),
            ("np_colors", _) => return bad("np_colors: cover or theme"),
            ("np_display", Value::String(s)) if ["cover", "vu"].contains(&s.as_str()) || plugin_view(s) => Some(Some(v.clone())),
            ("np_display", Value::Null) => Some(None),
            ("np_display", _) => return bad("np_display: cover (the usual view), vu (only the VU meter) or a plugin's view (\"plugin:view\")"),
            ("np_side", Value::String(s)) if ["none", "next", "album", "clock", "vu"].contains(&s.as_str()) => Some(Some(v.clone())),
            ("np_side", Value::Null) => Some(None),
            ("np_side", _) => return bad("np_side: none, next, album, clock or vu"),
            ("np_spectrum", Value::String(s)) if ["bottom", "behind"].contains(&s.as_str()) => Some(Some(v.clone())),
            ("np_background", Value::String(s)) if s == "cover" || plugin_view(s) => Some(Some(v.clone())),
            ("np_background", Value::Null) => Some(None),
            ("np_background", _) => return bad("np_background: cover (the blurred cover) or a plugin's visualizer that can run behind (\"plugin:view\")"),
            ("np_spectrum", Value::Null) => Some(None),
            ("np_spectrum", _) => return bad("np_spectrum: bottom or behind"),
            ("np_next", Value::Number(n)) if n.as_u64().is_some_and(|n| (1..=6).contains(&n)) => Some(Some(v.clone())),
            ("np_next", Value::Null) => Some(None),
            ("np_next", _) => return bad("np_next: how many tracks Up next shows, 1 to 6"),
            ("vu", Value::Null) => Some(None),
            ("vu", vu) => Some(Some(check_vu(vu)?)),
            ("icon_set", Value::String(s)) if ["", "hearth", "hearth-bold", "hearth-thin", "lucide"].contains(&s.as_str()) => Some(Some(v.clone())),
            ("layout", Value::Null) => Some(None),
            ("wave", Value::Null) => Some(None),
            ("wave", w) => Some(Some(check_wave(w)?)),
            ("layout", l) => Some(Some(check_layout(l)?)),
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

/// A plugin's Now Playing view: "<plugin id>:<view id>", both `[a-z0-9-]`.
fn plugin_view(s: &str) -> bool {
    let ok = |p: &str| !p.is_empty() && p.len() <= 41 && p.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-') && !p.starts_with('-');
    matches!(s.split_once(':'), Some((a, b)) if ok(a) && ok(b))
}

/// The VU meter's look: `{"style": "vintage", "channels": "stereo", "ref_db": -18, "peak_hold": true, "light": "warm"}`
/// (the web app's web/vu.js). Missing keys stay out (the defaults apply).
fn check_vu(v: &Value) -> Result<Value, Error> {
    let Value::Object(o) = v else { return bad("vu: an object like {\"style\": \"vintage\"}") };
    let mut out = Map::new();
    for (k, x) in o {
        let ok = match (k.as_str(), x) {
            ("style", Value::String(s)) if ["vintage", "led", "ppm", "neon"].contains(&s.as_str()) => true,
            ("channels", Value::String(s)) if s == "stereo" || s == "combined" => true,
            ("ref_db", Value::Number(n)) if n.as_f64().is_some_and(|d| (-24.0..=-9.0).contains(&d)) => true,
            ("peak_hold", Value::Bool(_)) => true,
            ("light", Value::String(s)) if ["bright", "warm", "dim"].contains(&s.as_str()) => true,
            ("light", _) => return bad("vu.light: bright, warm or dim"),
            ("style", _) => return bad("vu.style: vintage, led, ppm or neon"),
            ("channels", _) => return bad("vu.channels: stereo or combined"),
            ("ref_db", _) => return bad("vu.ref_db: -24 to -9"),
            ("peak_hold", _) => return bad("vu.peak_hold: true or false"),
            _ => false, // unknown keys are dropped
        };
        if ok {
            out.insert(k.clone(), x.clone());
        }
    }
    Ok(Value::Object(out))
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
        .map(|(id, name, data, updated_at)| Profile { id, name, data: serde_json::from_str::<Value>(&data).ok().and_then(|v| v.as_object().cloned()).unwrap_or_default(), updated_at })
        .collect()
}

fn save(settings: &Settings, p: &Profile) -> Result<(), Error> {
    settings.put_appearance_profile(&p.id, &p.name, &Value::Object(p.data.clone()).to_string(), p.updated_at).map_err(|e| Error::Bad(format!("saving: {e}")))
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
        update(&s, "default", None, Some(&obj(json!({ "icon_set": null })))).unwrap();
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
    fn layouts_are_checked() {
        let s = Settings::in_memory();
        let l = json!({
            "nav": { "order": ["queue", "albums", "bogus", "albums"], "hidden": ["eq", "settings"] },
            "nav.mobile": ["albums", "search", "queue", "zones", "settings"],
            "player": ["cover", "zone", "nope"], "card": [], "tracks": ["num", "dur"], "now": ["glow"],
            "start": "queue", "preset": "minimal", "future": 1
        });
        let p = update(&s, "default", None, Some(&obj(json!({ "layout": l })))).unwrap();
        assert_eq!(
            p.data["layout"],
            json!({
                "nav": { "order": ["queue", "albums"], "hidden": ["eq"] },
                "nav.mobile": ["albums", "search", "queue", "zones", "settings"],
                "player": ["cover", "zone"], "card": [], "tracks": ["num", "dur"], "now": ["glow"],
                "start": "queue", "preset": "minimal"
            }),
            "unknown and duplicate ids dropped, Settings can't be hidden"
        );
        for bad_layout in [
            json!("classic"),
            json!({ "nav": [] }),
            json!({ "player": "cover" }),
            json!({ "card": [1] }),
            json!({ "nav.mobile": ["albums", "artists", "search", "radio", "queue", "zones"] }),
            json!({ "start": "eq" }),
            json!({ "preset": "fancy" }),
        ] {
            assert!(update(&s, "default", None, Some(&obj(json!({ "layout": bad_layout.clone() })))).is_err(), "{bad_layout}");
        }
        // the VU meter
        let p = update(&s, "default", None, Some(&obj(json!({ "np_display": "vu", "vu": { "style": "neon", "channels": "combined", "ref_db": -20, "peak_hold": false, "light": "dim", "x": 1 } }))))
            .unwrap();
        assert_eq!(p.data["np_display"], "vu");
        assert!(plugin_view("milkdrop:main") && !plugin_view("milkdrop") && !plugin_view("Bad:x") && !plugin_view("a:") && !plugin_view("-a:b"));
        assert_eq!(p.data["vu"], json!({ "style": "neon", "channels": "combined", "ref_db": -20, "peak_hold": false, "light": "dim" }));
        for bad_vu in [json!({ "style": "plasma" }), json!({ "light": "disco" }), json!({ "ref_db": -40 }), json!({ "channels": 2 }), json!("vintage")] {
            assert!(update(&s, "default", None, Some(&obj(json!({ "vu": bad_vu.clone() })))).is_err(), "{bad_vu}");
        }
        assert!(update(&s, "default", None, Some(&obj(json!({ "np_display": "both" })))).is_err());
        // Now Playing's right side on wide screens, and the spectrum
        let p = update(&s, "default", None, Some(&obj(json!({ "np_side": "clock", "np_spectrum": "behind" })))).unwrap();
        assert_eq!((p.data["np_side"].clone(), p.data["np_spectrum"].clone()), (json!("clock"), json!("behind")));
        assert!(update(&s, "default", None, Some(&obj(json!({ "np_side": "lyrics" })))).is_err());
        assert!(update(&s, "default", None, Some(&obj(json!({ "np_spectrum": "top" })))).is_err());
        let p = update(&s, "default", None, Some(&obj(json!({ "np_background": "milkdrop:milkdrop" })))).unwrap();
        assert_eq!(p.data["np_background"], "milkdrop:milkdrop");
        assert!(update(&s, "default", None, Some(&obj(json!({ "np_background": "<script>" })))).is_err());
        assert_eq!(update(&s, "default", None, Some(&obj(json!({ "np_next": 2 })))).unwrap().data["np_next"], 2);
        for n in [json!(0), json!(7), json!("3")] {
            assert!(update(&s, "default", None, Some(&obj(json!({ "np_next": n.clone() })))).is_err(), "{n}");
        }
        // the zone control
        let p = update(
            &s,
            "default",
            None,
            Some(&obj(json!({ "layout": { "zone": ["icon", "track", "nope", "icon"], "zone.style": "chips", "zone.mobile": "compact", "zone.width": "wide", "zone.playing_only": true } }))),
        )
        .unwrap();
        assert_eq!(p.data["layout"], json!({ "zone": ["icon", "track"], "zone.style": "chips", "zone.mobile": "compact", "zone.width": "wide", "zone.playing_only": true }));
        let p = update(&s, "default", None, Some(&obj(json!({ "layout": { "zonepanel.actions": ["sleep", "eq", "fly"] } })))).unwrap();
        assert_eq!(p.data["layout"], json!({ "zonepanel.actions": ["sleep", "eq"] }));
        let p = update(
            &s,
            "default",
            None,
            Some(&obj(json!({ "layout": { "zonepanel": ["cover", "volume", "x"], "zonepanel.style": "tiles", "zonepanel.sort": "playing", "zonepanel.width": "wide", "zonepanel.expand": true } }))),
        )
        .unwrap();
        assert_eq!(p.data["layout"], json!({ "zonepanel": ["cover", "volume"], "zonepanel.style": "tiles", "zonepanel.sort": "playing", "zonepanel.width": "wide", "zonepanel.expand": true }));
        assert!(update(&s, "default", None, Some(&obj(json!({ "layout": { "zonepanel.labels": "icons" } })))).is_ok());
        for bad_l in [
            json!({ "zonepanel.labels": "emoji" }),
            json!({ "zonepanel.style": "grid" }),
            json!({ "zonepanel.sort": "size" }),
            json!({ "zonepanel.expand": 1 }),
            json!({ "zone.style": "list" }),
            json!({ "zone.width": 3 }),
            json!({ "zone.playing_only": "yes" }),
            json!({ "zone": "icon" }),
        ] {
            assert!(update(&s, "default", None, Some(&obj(json!({ "layout": bad_l.clone() })))).is_err(), "{bad_l}");
        }
        // Now Playing colours
        assert_eq!(update(&s, "default", None, Some(&obj(json!({ "np_colors": "theme" })))).unwrap().data["np_colors"], "theme");
        assert!(update(&s, "default", None, Some(&obj(json!({ "np_colors": "rainbow" })))).is_err());
        // the Inputs view: in the sidebar order, hideable, a start page
        let p = update(&s, "default", None, Some(&obj(json!({ "layout": { "nav": { "order": ["radio", "inputs"], "hidden": ["inputs"] }, "start": "inputs" } })))).unwrap();
        assert_eq!(p.data["layout"], json!({ "nav": { "order": ["radio", "inputs"], "hidden": ["inputs"] }, "start": "inputs" }));
        assert!(!update(&s, "default", None, Some(&obj(json!({ "layout": null })))).unwrap().data.contains_key("layout"));
    }

    #[test]
    fn wave_places_are_checked() {
        let ok = check_wave(&json!({ "now": { "source": "live", "theme": "neon-glow:soft", "future": 1 }, "bar": { "source": "plain" } })).unwrap();
        assert_eq!(ok, json!({ "now": { "source": "live", "theme": "neon-glow:soft" }, "bar": { "source": "plain" } }));
        assert!(check_wave(&json!({ "now": { "theme": "../x" } })).is_err(), "bad wave theme id");
        let c = check_wave(&json!({ "colors": { "neon-glow": { "played": "#ff3cac", "rest-opacity": 0.4, "glow": "accent" } } })).unwrap();
        assert_eq!(c["colors"]["neon-glow"]["played"], "#ff3cac");
        assert!(check_wave(&json!({ "colors": { "neon-glow": { "played": "url(x)" } } })).is_err());
        assert!(check_wave(&json!({ "colors": { "neon-glow": { "wobble": "#fff" } } })).is_err());
        assert!(check_wave(&json!({ "colors": { "../x": { "played": "#fff" } } })).is_err());
        assert!(check_wave(&json!({ "side": { "source": "live" } })).is_err(), "unknown place");
        assert!(check_wave(&json!({ "now": { "source": "scope" } })).is_err(), "old name isn't a source");
        assert!(check_wave(&json!("live")).is_err());
        assert!(check_patch(json!({ "wave": null }).as_object().unwrap()).unwrap() == vec![("wave".to_string(), None)]);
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
