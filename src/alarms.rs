//! Alarms: at a set local time (on chosen weekdays), a zone starts playing an album, playlist,
//! radio station or live input at a set volume, fading in. Speakers that belong together are
//! grouped first. Stored in the settings database.

use std::time::Duration;

use anyhow::{Result, anyhow, bail};
use chrono::{Datelike, Local, Timelike};
use serde::{Deserialize, Serialize};

use crate::api::{AppState, input_item, radio_item};
use crate::zone::{Cmd, QueueItem};

const KEY: &str = "alarms";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Source {
    Album { id: i64 },
    Playlist { id: i64 },
    Radio { station: crate::services::radio::Station },
    Input { id: String },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Alarm {
    #[serde(default)]
    pub id: String,
    #[serde(default = "yes")]
    pub enabled: bool,
    /// Local time "HH:MM".
    pub time: String,
    /// ISO weekdays 1 (Mon) … 7 (Sun); empty = every day.
    #[serde(default)]
    pub days: Vec<u8>,
    /// Outputs to play on (grouped into one zone if several).
    pub outputs: Vec<String>,
    pub source: Source,
    /// Volume 0–100 set on every output before playing.
    pub volume: u32,
    /// Fade-in duration in seconds.
    #[serde(default = "default_fade")]
    pub fade_s: u32,
    /// Date ("YYYY-MM-DD") it last went off, so it fires once per day.
    #[serde(default)]
    pub last_fired: Option<String>,
}

fn yes() -> bool {
    true
}
fn default_fade() -> u32 {
    30
}

fn parse_time(t: &str) -> Option<(u32, u32)> {
    let (h, m) = t.split_once(':')?;
    let (h, m) = (h.parse().ok()?, m.parse().ok()?);
    (h < 24 && m < 60).then_some((h, m))
}

impl Alarm {
    pub fn validate(&mut self) -> Result<()> {
        if parse_time(&self.time).is_none() {
            bail!("time must be HH:MM");
        }
        if self.outputs.is_empty() {
            bail!("choose at least one speaker");
        }
        self.days.retain(|d| (1..=7).contains(d));
        self.days.sort_unstable();
        self.days.dedup();
        self.volume = self.volume.min(100);
        self.fade_s = self.fade_s.min(600);
        if self.id.is_empty() {
            self.id = crate::auth::random_token()[..12].to_string();
        }
        Ok(())
    }

    /// Due at this local minute (and not yet fired today)?
    fn due(&self, now: &chrono::DateTime<Local>) -> bool {
        let Some((h, m)) = parse_time(&self.time) else { return false };
        let today = now.format("%Y-%m-%d").to_string();
        self.enabled
            && now.hour() == h
            && now.minute() == m
            && (self.days.is_empty() || self.days.contains(&(now.weekday().number_from_monday() as u8)))
            && self.last_fired.as_deref() != Some(today.as_str())
    }
}

pub fn list(s: &AppState) -> Vec<Alarm> {
    s.zones.settings().kv(KEY).and_then(|j| serde_json::from_str(&j).ok()).unwrap_or_default()
}

fn store(s: &AppState, alarms: &[Alarm]) -> Result<()> {
    s.zones.settings().set_kv(KEY, &serde_json::to_string(alarms)?)
}

pub fn save(s: &AppState, mut a: Alarm) -> Result<Alarm> {
    a.validate()?;
    let mut all = list(s);
    match all.iter_mut().find(|x| x.id == a.id) {
        Some(x) => {
            a.last_fired = x.last_fired.clone();
            *x = a.clone();
        }
        None => all.push(a.clone()),
    }
    store(s, &all)?;
    Ok(a)
}

pub fn delete(s: &AppState, id: &str) -> Result<()> {
    let mut all = list(s);
    all.retain(|a| a.id != id);
    store(s, &all)
}

/// Make the alarm's outputs one zone (grouping idle zones as needed) and return its id.
fn target_zone(s: &AppState, outputs: &[String]) -> Result<String> {
    let zones: Vec<String> = outputs.iter().filter_map(|o| s.zones.zone_of_output(o)).collect();
    if zones.len() != outputs.len() {
        bail!("not all speakers of the alarm are available");
    }
    let mut unique = zones.clone();
    unique.dedup();
    let leader = unique[0].clone();
    if unique.len() > 1 {
        s.zones.group(&leader, &unique[1..])?;
    }
    Ok(s.zones.zone_of_output(&outputs[0]).unwrap_or(leader))
}

fn items(s: &AppState, src: &Source) -> Result<Vec<QueueItem>> {
    Ok(match src {
        Source::Album { id } => s.lib.album_tracks(*id)?.into_iter().map(Into::into).collect(),
        Source::Playlist { id } => s
            .lib
            .playlist_items(*id)?
            .ok_or_else(|| anyhow!("playlist is gone"))?
            .1
            .into_iter()
            .map(|it| match it {
                crate::library::collections::PlaylistItem::Local(t) => t.into(),
                crate::library::collections::PlaylistItem::Spotify(t) => crate::api::spotify_item(t),
            })
            .collect(),
        Source::Radio { station } => vec![radio_item(station)?],
        Source::Input { id } => vec![input_item(&*crate::capture::get(id).ok_or_else(|| anyhow!("live input not available"))?)],
    })
}

/// Start an alarm now.
pub fn fire(s: &AppState, a: &Alarm) -> Result<()> {
    let zone = target_zone(s, &a.outputs)?;
    let items = items(s, &a.source)?;
    if items.is_empty() {
        bail!("nothing to play");
    }
    for o in &a.outputs {
        if let Some(out) = s.zones.output(o) {
            out.set_muted(false);
            out.set_volume(a.volume);
        }
    }
    s.zones.send(&zone, Cmd::SetQueue { items, start: 0, position_ms: 0, play: true })?;
    if a.fade_s > 0 {
        s.zones.send(&zone, Cmd::Fade { out: false, ms: a.fade_s as u64 * 1000 })?;
    }
    tracing::info!("alarm {} ({}) started in zone {zone}", a.id, a.time);
    Ok(())
}

/// Check alarms every few seconds against local time.
pub fn start(s: AppState) {
    std::thread::Builder::new()
        .name("alarms".into())
        .spawn(move || {
            loop {
                std::thread::sleep(Duration::from_secs(5));
                // switched off in Settings → Plugins: no alarm fires (they stay saved)
                if !crate::builtins::on("core.alarms") {
                    continue;
                }
                let now = Local::now();
                let mut all = list(&s);
                let mut changed = false;
                for a in all.iter_mut().filter(|a| a.due(&now)) {
                    a.last_fired = Some(now.format("%Y-%m-%d").to_string());
                    changed = true;
                    if let Err(e) = fire(&s, a) {
                        tracing::warn!("alarm {} ({}) failed: {e:#}", a.id, a.time);
                    }
                }
                if changed {
                    let _ = store(&s, &all);
                }
            }
        })
        .expect("spawn alarms");
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn due_once_per_day_on_chosen_days() {
        let mut a = Alarm {
            id: String::new(),
            enabled: true,
            time: "07:30".into(),
            days: vec![1, 2, 3, 4, 5, 9],
            outputs: vec!["x".into()],
            source: Source::Album { id: 1 },
            volume: 120,
            fade_s: 30,
            last_fired: None,
        };
        a.validate().unwrap();
        assert_eq!((a.days.len(), a.volume, a.id.len()), (5, 100, 12));
        let monday = Local.with_ymd_and_hms(2026, 11, 23, 7, 30, 10).unwrap();
        let saturday = Local.with_ymd_and_hms(2026, 11, 21, 7, 30, 10).unwrap();
        assert!(a.due(&monday));
        assert!(!a.due(&saturday));
        assert!(!a.due(&Local.with_ymd_and_hms(2026, 11, 23, 7, 31, 0).unwrap()));
        a.last_fired = Some("2026-11-23".into());
        assert!(!a.due(&monday), "fires once per day");
        let mut bad = a.clone();
        bad.time = "25:00".into();
        assert!(bad.validate().is_err());
    }
}
