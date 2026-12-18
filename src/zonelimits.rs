//! Zone permissions and limits (multi-user plan, phase 7).
//!
//! Admins set rules per speaker (output), for a role (users, listeners) or one person:
//! - **May control:** off makes zones with that speaker view-only for them (no playing,
//!   pausing, adding, volume, grouping).
//! - **Highest volume:** they can't set the speaker louder.
//! - **Quiet hours** (e.g. 20:00–07:00): a lower highest volume, and optionally no playing (only
//!   pausing, stopping, a lower volume and tidying the queue).
//!
//! A person's own rule for a speaker wins over their role's. Admins are never limited; guests
//! count as listeners, devices (kiosk screens, bridges) as users. A zone of several speakers
//! takes the strictest of them. The rules live in the settings table (`zone_limits`); checks
//! are on the server (`crate::auth::guard` for "may control", the playback handlers for volume
//! and quiet hours), and `/api/me` gives the web app the rules that apply to the person asking.

use std::collections::HashMap;
use std::sync::OnceLock;

use axum::http::StatusCode;
use chrono::{NaiveTime, Timelike};
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};

use crate::api::ApiError;
use crate::auth::Who;
use crate::settings::Settings;
use crate::users::Role;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Quiet {
    /// "HH:MM", local time; `to` before `from` runs over midnight; equal: all day.
    pub from: String,
    pub to: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_volume: Option<u32>,
    /// No playing during these hours (pausing, stopping, a lower volume still work).
    #[serde(default)]
    pub no_play: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Rule {
    /// "role:user", "role:listener" or "user:<id>".
    pub who: String,
    /// The speaker (output id).
    pub output: String,
    #[serde(default = "yes")]
    pub control: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_volume: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quiet: Option<Quiet>,
}

fn yes() -> bool {
    true
}

fn parse_time(s: &str) -> Option<NaiveTime> {
    NaiveTime::parse_from_str(s.trim(), "%H:%M").ok()
}

impl Quiet {
    /// Whether `t` is inside these hours.
    pub fn active(&self, t: NaiveTime) -> bool {
        let (Some(f), Some(to)) = (parse_time(&self.from), parse_time(&self.to)) else { return false };
        let t = NaiveTime::from_hms_opt(t.hour(), t.minute(), 0).unwrap_or(t);
        if f == to {
            true
        } else if f < to {
            f <= t && t < to
        } else {
            t >= f || t < to
        }
    }
}

/// Checks a rule list before it is saved: known targets, times, volumes 0–100.
pub fn validate(rules: &[Rule]) -> Result<(), String> {
    for r in rules {
        let ok_who = matches!(r.who.as_str(), "role:user" | "role:listener") || r.who.strip_prefix("user:").is_some_and(|n| n.parse::<i64>().is_ok());
        if !ok_who {
            return Err(format!("unknown target \"{}\" (role:user, role:listener or user:<id>)", r.who));
        }
        if r.output.trim().is_empty() {
            return Err("a rule needs a speaker".into());
        }
        if r.max_volume.is_some_and(|v| v > 100) || r.quiet.as_ref().and_then(|q| q.max_volume).is_some_and(|v| v > 100) {
            return Err("volumes go from 0 to 100".into());
        }
        if let Some(q) = &r.quiet {
            if parse_time(&q.from).is_none() || parse_time(&q.to).is_none() {
                return Err("quiet hours need times like 20:00".into());
            }
        }
    }
    let mut seen = std::collections::HashSet::new();
    for r in rules {
        if !seen.insert((r.who.as_str(), r.output.as_str())) {
            return Err("one rule per speaker and person or role".into());
        }
    }
    Ok(())
}

fn store() -> &'static RwLock<Option<Vec<Rule>>> {
    static R: OnceLock<RwLock<Option<Vec<Rule>>>> = OnceLock::new();
    R.get_or_init(|| RwLock::new(None))
}

pub fn rules(settings: &Settings) -> Vec<Rule> {
    if let Some(r) = store().read().clone() {
        return r;
    }
    let r: Vec<Rule> = settings.kv("zone_limits").and_then(|j| serde_json::from_str(&j).ok()).unwrap_or_default();
    *store().write() = Some(r.clone());
    r
}

pub fn set_rules(settings: &Settings, rules: Vec<Rule>) -> anyhow::Result<Vec<Rule>> {
    validate(&rules).map_err(anyhow::Error::msg)?;
    settings.set_kv("zone_limits", &serde_json::to_string(&rules)?)?;
    *store().write() = Some(rules.clone());
    Ok(rules)
}

/// Forget the cached rules (tests).
#[cfg(test)]
pub fn reset() {
    *store().write() = None;
}

/// The targets that apply to `who`, most specific first (`None`: never limited).
fn targets(who: &Who) -> Option<Vec<String>> {
    match who {
        Who::Open | Who::Key | Who::Nobody => None,
        Who::User { user, .. } if user.role == Role::Admin => None,
        Who::User { user, .. } => Some(vec![format!("user:{}", user.id), format!("role:{}", if user.role == Role::User { "user" } else { "listener" })]),
        Who::Guest => Some(vec!["role:listener".into()]),
        Who::Device { .. } => Some(vec!["role:user".into()]),
    }
}

/// The rule for each speaker that applies to `who` (their own over their role's).
pub fn applying(settings: &Settings, who: &Who) -> HashMap<String, Rule> {
    let Some(t) = targets(who) else { return HashMap::new() };
    let all = rules(settings);
    let mut out: HashMap<String, Rule> = HashMap::new();
    for target in t.iter().rev() {
        for r in all.iter().filter(|r| &r.who == target) {
            out.insert(r.output.clone(), r.clone());
        }
    }
    out
}

/// What `who` may do in a zone of these speakers at `now`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Limits {
    pub view_only: bool,
    pub max_volume: Option<u32>,
    /// Quiet hours now: until when, and whether playing is off.
    pub quiet_until: Option<String>,
    pub no_play: bool,
}

pub fn limits_at(applying: &HashMap<String, Rule>, outputs: &[String], now: NaiveTime) -> Limits {
    let mut l = Limits::default();
    let min = |a: Option<u32>, b: Option<u32>| match (a, b) {
        (Some(x), Some(y)) => Some(x.min(y)),
        (x, None) => x,
        (None, y) => y,
    };
    for o in outputs {
        let Some(r) = applying.get(o) else { continue };
        l.view_only |= !r.control;
        l.max_volume = min(l.max_volume, r.max_volume);
        if let Some(q) = r.quiet.as_ref().filter(|q| q.active(now)) {
            l.max_volume = min(l.max_volume, q.max_volume);
            l.no_play |= q.no_play;
            l.quiet_until = Some(q.to.clone());
        }
    }
    l
}

fn now() -> NaiveTime {
    chrono::Local::now().time()
}

fn zone_outputs(s: &crate::api::AppState, zone: &str) -> Option<(String, Vec<String>)> {
    s.zones.snapshot(zone).map(|z| (z.name.clone(), z.outputs.iter().map(|o| o.id.clone()).collect()))
}

/// The limits for `who` in a zone (none for a zone that doesn't exist).
pub fn for_zone(s: &crate::api::AppState, who: &Who, zone: &str) -> (String, Limits) {
    let a = applying(s.zones.settings(), who);
    if a.is_empty() {
        return (String::new(), Limits::default());
    }
    match zone_outputs(s, zone) {
        Some((name, outs)) => {
            let l = limits_at(&a, &outs, now());
            (name, l)
        }
        None => (String::new(), Limits::default()),
    }
}

fn refuse(msg: String) -> ApiError {
    ApiError(StatusCode::FORBIDDEN, msg)
}

/// May `who` control this zone at all (not view-only)?
pub fn require_control(s: &crate::api::AppState, who: &Who, zone: &str) -> Result<(), ApiError> {
    let (name, l) = for_zone(s, who, zone);
    if l.view_only {
        return Err(refuse(format!("you may only look at {name}, not control it")));
    }
    Ok(())
}

/// May `who` start or continue playing here now (quiet hours)?
pub fn require_play(s: &crate::api::AppState, who: &Who, zone: &str) -> Result<(), ApiError> {
    let (name, l) = for_zone(s, who, zone);
    if l.view_only {
        return Err(refuse(format!("you may only look at {name}, not control it")));
    }
    if l.no_play {
        return Err(refuse(format!("quiet hours in {name}: no playing until {}", l.quiet_until.unwrap_or_default())));
    }
    Ok(())
}

fn too_loud(name: &str, max: u32, l: &Limits) -> ApiError {
    let during = l.quiet_until.as_ref().map(|u| format!(" during quiet hours (until {u})")).unwrap_or_default();
    refuse(format!("the most you may set in {name} is {max}{during}"))
}

/// May `who` set this zone to `volume`? (Turning it down is always fine.)
pub fn require_volume(s: &crate::api::AppState, who: &Who, zone: &str, volume: u32) -> Result<(), ApiError> {
    let (name, l) = for_zone(s, who, zone);
    if l.view_only {
        return Err(refuse(format!("you may only look at {name}, not control it")));
    }
    let loudest = s.zones.snapshot(zone).and_then(|z| z.outputs.iter().map(|o| o.volume).max()).unwrap_or(0);
    match l.max_volume {
        Some(max) if volume > max && volume > loudest => Err(too_loud(&name, max, &l)),
        _ => Ok(()),
    }
}

/// May `who` set this speaker to `volume` (or change it at all, `None`)?
pub fn require_output(s: &crate::api::AppState, who: &Who, output: &str, volume: Option<u32>) -> Result<(), ApiError> {
    let a = applying(s.zones.settings(), who);
    let Some(r) = a.get(output) else { return Ok(()) };
    let name = s.zones.output(output).map(|o| o.info().name).unwrap_or_else(|| output.to_string());
    let l = limits_at(&a, &[output.to_string()], now());
    if !r.control {
        return Err(refuse(format!("you may only look at {name}, not control it")));
    }
    match (volume, l.max_volume) {
        (Some(v), Some(max)) if v > max => Err(too_loud(&name, max, &l)),
        _ => Ok(()),
    }
}

/// The zone id in a write route's path that "may control" applies to (not renaming, the icon,
/// or what only reads).
pub fn zone_in_path(matched: &str, path: &str) -> Option<String> {
    let rest = matched.strip_prefix("/api/zones/{id}/")?;
    if matches!(rest, "name" | "icon" | "listen") {
        return None;
    }
    let id = path.strip_prefix("/api/zones/")?.split('/').next()?;
    Some(percent_decode(id))
}

/// The output id in a route's path that "may control" applies to (its volume).
pub fn output_in_path(matched: &str, path: &str) -> Option<String> {
    if matched != "/api/outputs/{id}/volume" {
        return None;
    }
    Some(percent_decode(path.strip_prefix("/api/outputs/")?.split('/').next()?))
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// For `/api/me`: the rule per speaker that applies to this person.
pub fn for_me(settings: &Settings, who: &Who) -> serde_json::Value {
    let a = applying(settings, who);
    serde_json::to_value(a).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(s: &str) -> NaiveTime {
        parse_time(s).unwrap()
    }

    #[test]
    fn quiet_hours_over_midnight_and_within_a_day() {
        let night = Quiet { from: "20:00".into(), to: "07:00".into(), max_volume: None, no_play: true };
        assert!(night.active(t("20:00")) && night.active(t("23:59")) && night.active(t("06:59")));
        assert!(!night.active(t("07:00")) && !night.active(t("12:00")) && !night.active(t("19:59")));
        let noon = Quiet { from: "12:00".into(), to: "14:00".into(), max_volume: None, no_play: false };
        assert!(noon.active(t("12:30")) && !noon.active(t("14:00")) && !noon.active(t("11:59")));
        let all = Quiet { from: "00:00".into(), to: "00:00".into(), max_volume: None, no_play: false };
        assert!(all.active(t("03:00")));
    }

    #[test]
    fn own_rule_wins_strictest_speaker_counts() {
        let s = Settings::in_memory();
        reset();
        let rules = vec![
            Rule {
                who: "role:listener".into(),
                output: "a".into(),
                control: true,
                max_volume: Some(50),
                quiet: Some(Quiet { from: "20:00".into(), to: "07:00".into(), max_volume: Some(20), no_play: true }),
            },
            Rule { who: "role:listener".into(), output: "b".into(), control: false, max_volume: None, quiet: None },
            Rule { who: "user:7".into(), output: "a".into(), control: true, max_volume: Some(80), quiet: None },
        ];
        set_rules(&s, rules).unwrap();
        let guest = applying(&s, &Who::Guest);
        assert_eq!(limits_at(&guest, &["a".into()], t("12:00")), Limits { view_only: false, max_volume: Some(50), quiet_until: None, no_play: false });
        assert_eq!(limits_at(&guest, &["a".into()], t("21:00")), Limits { view_only: false, max_volume: Some(20), quiet_until: Some("07:00".into()), no_play: true });
        assert!(limits_at(&guest, &["a".into(), "b".into()], t("12:00")).view_only, "a group with a view-only speaker is view-only");
        let mut user =
            crate::users::User { id: 7, name: "Kid".into(), role: Role::Listener, color: String::new(), has_pin: false, disabled: false, created: 0, last_seen: None, avatar: None, ipa: None };
        let kid = applying(&s, &Who::User { user: user.clone(), session: "web".into() });
        assert_eq!(limits_at(&kid, &["a".into()], t("21:00")).max_volume, Some(80), "their own rule for a speaker wins");
        assert!(limits_at(&kid, &["b".into()], t("12:00")).view_only, "the role's rule for other speakers still applies");
        user.role = Role::Admin;
        assert!(applying(&s, &Who::User { user, session: "web".into() }).is_empty(), "admins aren't limited");
        assert!(applying(&s, &Who::Device { id: None, label: "x".into() }).is_empty(), "devices count as users");
        reset();
    }

    #[test]
    fn checks_rules_and_paths() {
        let r = |who: &str| Rule { who: who.into(), output: "a".into(), control: true, max_volume: None, quiet: None };
        assert!(validate(&[r("role:user"), r("user:3")]).is_ok());
        assert!(validate(&[r("role:admin")]).is_err() && validate(&[r("user:x")]).is_err());
        assert!(validate(&[r("role:user"), r("role:user")]).is_err());
        let mut bad = r("role:user");
        bad.quiet = Some(Quiet { from: "8pm".into(), to: "07:00".into(), max_volume: None, no_play: false });
        assert!(validate(&[bad]).is_err());
        assert_eq!(zone_in_path("/api/zones/{id}/control", "/api/zones/z%3A1/control"), Some("z:1".into()));
        assert_eq!(zone_in_path("/api/zones/{id}/name", "/api/zones/z1/name"), None);
        assert_eq!(output_in_path("/api/outputs/{id}/volume", "/api/outputs/null-0/volume"), Some("null-0".into()));
    }
}
