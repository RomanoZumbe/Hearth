//! Hardware and system volume for sound cards: Hearth's volume slider moves the card's own
//! mixer (direct `hw:` cards: the ALSA mixer, e.g. "PCM" or "Master") or the system output
//! volume (the `default` device: PipeWire via `wpctl`, PulseAudio via `pactl`), instead of
//! scaling the samples. The audio then reaches the DAC unchanged, quiet listening keeps the
//! full resolution, and the machine's own volume keys and Hearth stay in step.
//!
//! Levels are 0–100 on a loudness-like scale: ALSA mixers with a wide dB range use the same
//! "mapped volume" idea as desktop mixers (cubic-ish), narrow ones the raw steps; `wpctl` and
//! `pactl` percentages are already on such a scale. Cards without a usable control (HDMI, many
//! USB DACs) keep Hearth's software volume.
//!
//! Tests: an output in `HEARTH_FAKE_DEVICES` with `"mixer": "<file.json>"` gets a fake mixer
//! whose level lives in that file (`{"volume": 40, "muted": false}`); writing the file
//! simulates someone turning the knob on the machine.

use std::path::PathBuf;
use std::process::{Command, Stdio};

use anyhow::{Context, Result, anyhow, bail};

/// A mixer level: 0–100 and mute.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Level {
    pub volume: u32,
    #[serde(default)]
    pub muted: bool,
}

/// A card's volume control.
#[derive(Debug, Clone, PartialEq)]
pub enum Mixer {
    /// ALSA simple mixer element on a card (`hw:CARD=…`).
    Alsa { card: String, element: String },
    /// System output volume through PipeWire's `wpctl`.
    Wpctl,
    /// System output volume through PulseAudio's `pactl`.
    Pactl,
    /// Test mixer kept in a file.
    Fake(PathBuf),
}

/// Element names tried in order on a card.
const ELEMENTS: [&str; 6] = ["Master", "PCM", "Speaker", "Headphone", "Digital", "Playback"];

impl Mixer {
    /// The volume control for a sound card id, if it has a usable one.
    pub fn find(dev_id: &str) -> Option<Mixer> {
        if crate::devices::faked() {
            return crate::devices::fake_mixer(dev_id).map(Mixer::Fake);
        }
        match dev_id {
            "default" | "alsa:default" | "alsa:pipewire" | "alsa:pulse" => {
                if command_works("wpctl", &["get-volume", "@DEFAULT_AUDIO_SINK@"]) {
                    Some(Mixer::Wpctl)
                } else if command_works("pactl", &["get-sink-volume", "@DEFAULT_SINK@"]) {
                    Some(Mixer::Pactl)
                } else {
                    None
                }
            }
            id => {
                let card = alsa_card(id)?;
                let element = alsa_element(&card)?;
                Some(Mixer::Alsa { card, element })
            }
        }
    }

    /// Shown in Hearth, e.g. "card mixer “PCM”" or "system volume (PipeWire)".
    pub fn describe(&self) -> String {
        match self {
            Mixer::Alsa { element, .. } => format!("card mixer “{element}”"),
            Mixer::Wpctl => "system volume (PipeWire)".into(),
            Mixer::Pactl => "system volume (PulseAudio)".into(),
            Mixer::Fake(_) => "test mixer".into(),
        }
    }

    /// Whether this is the machine's system volume (affects everything playing there).
    pub fn is_system(&self) -> bool {
        matches!(self, Mixer::Wpctl | Mixer::Pactl)
    }

    pub fn get(&self) -> Result<Level> {
        match self {
            Mixer::Alsa { card, element } => alsa_get(card, element),
            Mixer::Wpctl => parse_wpctl(&run("wpctl", &["get-volume", "@DEFAULT_AUDIO_SINK@"])?),
            Mixer::Pactl => {
                let vol = parse_pactl_volume(&run("pactl", &["get-sink-volume", "@DEFAULT_SINK@"])?)?;
                let muted = run("pactl", &["get-sink-mute", "@DEFAULT_SINK@"])?.contains("yes");
                Ok(Level { volume: vol, muted })
            }
            Mixer::Fake(p) => {
                let t = std::fs::read_to_string(p).with_context(|| format!("reading {}", p.display()))?;
                let l: Level = serde_json::from_str(&t)?;
                Ok(Level { volume: l.volume.min(100), ..l })
            }
        }
    }

    pub fn set(&self, l: Level) -> Result<()> {
        let v = l.volume.min(100);
        match self {
            Mixer::Alsa { card, element } => alsa_set(card, element, Level { volume: v, muted: l.muted }),
            Mixer::Wpctl => {
                run("wpctl", &["set-volume", "@DEFAULT_AUDIO_SINK@", &format!("{:.2}", v as f64 / 100.0)])?;
                run("wpctl", &["set-mute", "@DEFAULT_AUDIO_SINK@", if l.muted { "1" } else { "0" }])?;
                Ok(())
            }
            Mixer::Pactl => {
                run("pactl", &["set-sink-volume", "@DEFAULT_SINK@", &format!("{v}%")])?;
                run("pactl", &["set-sink-mute", "@DEFAULT_SINK@", if l.muted { "1" } else { "0" }])?;
                Ok(())
            }
            Mixer::Fake(p) => {
                let tmp = p.with_extension("tmp");
                std::fs::write(&tmp, serde_json::to_string(&Level { volume: v, muted: l.muted })?)?;
                std::fs::rename(&tmp, p)?;
                Ok(())
            }
        }
    }
}

/// A card's mixer in use: one thread applies levels (only the latest of quick slider moves)
/// and polls for changes made on the machine (volume keys, desktop mixer), so the mixer is
/// never touched from two threads. Stops when dropped.
pub struct Control {
    mixer: Mixer,
    tx: crossbeam_channel::Sender<Option<Level>>,
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl Control {
    /// Start controlling `mixer`. `on_change` gets levels changed on the machine itself (not
    /// the ones set through [`Control::set`]); it runs on the control's thread.
    pub fn start(mixer: Mixer, poll: std::time::Duration, mut on_change: impl FnMut(Level) + Send + 'static) -> Result<(Self, Level)> {
        let first = mixer.get()?;
        let (tx, rx) = crossbeam_channel::bounded::<Option<Level>>(16);
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (m, st) = (mixer.clone(), stop.clone());
        std::thread::Builder::new().name("mixer".into()).spawn(move || {
            use crossbeam_channel::RecvTimeoutError;
            use std::sync::atomic::Ordering;
            let mut last = first;
            loop {
                match rx.recv_timeout(poll) {
                    Ok(Some(mut want)) => {
                        // Only the newest of queued levels matters.
                        while let Ok(Some(newer)) = rx.try_recv() {
                            want = newer;
                        }
                        match m.set(want) {
                            // Remember what the mixer reports now (its steps may round).
                            Ok(()) => last = m.get().unwrap_or(want),
                            Err(e) => tracing::warn!("{}: {e:#}", m.describe()),
                        }
                    }
                    Ok(None) | Err(RecvTimeoutError::Disconnected) => return,
                    Err(RecvTimeoutError::Timeout) => {}
                }
                if st.load(Ordering::Relaxed) {
                    return;
                }
                if let Ok(now) = m.get() {
                    if now != last {
                        last = now;
                        on_change(now);
                    }
                }
            }
        })?;
        Ok((Self { mixer, tx, stop }, first))
    }

    /// Ask for a level (applied on the control's thread; returns at once).
    pub fn set(&self, l: Level) {
        let _ = self.tx.try_send(Some(l));
    }

    pub fn mixer(&self) -> &Mixer {
        &self.mixer
    }
}

impl Drop for Control {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
        let _ = self.tx.try_send(None);
    }
}

fn command_works(cmd: &str, args: &[&str]) -> bool {
    Command::new(cmd).args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success())
}

fn run(cmd: &str, args: &[&str]) -> Result<String> {
    let out = Command::new(cmd).args(args).stdin(Stdio::null()).stderr(Stdio::null()).output().with_context(|| format!("running {cmd}"))?;
    if !out.status.success() {
        bail!("{cmd} {} failed", args.join(" "));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// "Volume: 0.40 [MUTED]" → 40, muted.
fn parse_wpctl(s: &str) -> Result<Level> {
    let rest = s.trim().strip_prefix("Volume:").ok_or_else(|| anyhow!("unexpected wpctl output: {s}"))?;
    let v: f64 = rest.split_whitespace().next().ok_or_else(|| anyhow!("no volume"))?.parse()?;
    Ok(Level { volume: (v * 100.0).round().clamp(0.0, 100.0) as u32, muted: rest.contains("MUTED") })
}

/// "Volume: front-left: 26214 /  40% / -23.88 dB,   front-right: …" → 40 (first channel).
fn parse_pactl_volume(s: &str) -> Result<u32> {
    let pct = s.split('/').nth(1).ok_or_else(|| anyhow!("unexpected pactl output: {s}"))?.trim().trim_end_matches('%');
    Ok(pct.trim().parse::<u32>()?.min(100))
}

/// The ALSA card of a direct hardware device: "alsa:hw:CARD=PCH,DEV=0" → "hw:CARD=PCH". Only
/// the card's first device: other devices on the same card (HDMI, digital) aren't controlled
/// by its analog mixer.
fn alsa_card(id: &str) -> Option<String> {
    let hw = id.strip_prefix("alsa:").unwrap_or(id).strip_prefix("hw:")?;
    let (card, dev) = match hw.split_once(',') {
        Some((c, d)) => (c, d),
        None => (hw, "0"),
    };
    let dev = dev.strip_prefix("DEV=").unwrap_or(dev);
    (dev == "0").then(|| format!("hw:{card}"))
}

fn alsa_element(card: &str) -> Option<String> {
    let m = alsa::mixer::Mixer::new(card, false).ok()?;
    for name in ELEMENTS {
        if let Some(s) = m.find_selem(&alsa::mixer::SelemId::new(name, 0)) {
            if s.has_playback_volume() {
                return Some(name.to_string());
            }
        }
    }
    None
}

/// How percent maps to the element: wide dB ranges like a desktop mixer, else raw steps.
fn mapped(range_db: (i64, i64)) -> bool {
    range_db.1 - range_db.0 > 2400 // more than 24 dB (values in 1/100 dB)
}

/// 0–1 "mapped" position → 1/100 dB, and back (perceived loudness grows evenly).
fn pos_to_db(pos: f64, (min, max): (i64, i64)) -> i64 {
    let min_norm = 10f64.powf((min - max) as f64 / 6000.0);
    let n = pos.clamp(0.0, 1.0) * (1.0 - min_norm) + min_norm;
    (6000.0 * n.log10()).round() as i64 + max
}

fn db_to_pos(db: i64, (min, max): (i64, i64)) -> f64 {
    let min_norm = 10f64.powf((min - max) as f64 / 6000.0);
    let n = 10f64.powf((db - max) as f64 / 6000.0);
    ((n - min_norm) / (1.0 - min_norm)).clamp(0.0, 1.0)
}

fn alsa_selem<'a>(m: &'a alsa::mixer::Mixer, element: &str) -> Result<alsa::mixer::Selem<'a>> {
    m.find_selem(&alsa::mixer::SelemId::new(element, 0)).ok_or_else(|| anyhow!("mixer element {element} not found"))
}

fn alsa_get(card: &str, element: &str) -> Result<Level> {
    use alsa::mixer::SelemChannelId;
    let m = alsa::mixer::Mixer::new(card, false)?;
    let s = alsa_selem(&m, element)?;
    let ch = SelemChannelId::mono();
    let (rmin, rmax) = s.get_playback_volume_range();
    let (dmin, dmax) = s.get_playback_db_range();
    let range_db = (dmin.0, dmax.0);
    let pos = if mapped(range_db) {
        db_to_pos(s.get_playback_vol_db(ch)?.0, range_db)
    } else if rmax > rmin {
        (s.get_playback_volume(ch)? - rmin) as f64 / (rmax - rmin) as f64
    } else {
        1.0
    };
    let muted = s.has_playback_switch() && s.get_playback_switch(ch)? == 0;
    Ok(Level { volume: (pos * 100.0).round() as u32, muted })
}

fn alsa_set(card: &str, element: &str, l: Level) -> Result<()> {
    let m = alsa::mixer::Mixer::new(card, false)?;
    let s = alsa_selem(&m, element)?;
    let (rmin, rmax) = s.get_playback_volume_range();
    let (dmin, dmax) = s.get_playback_db_range();
    let range_db = (dmin.0, dmax.0);
    let pos = l.volume as f64 / 100.0;
    if l.volume == 0 {
        s.set_playback_volume_all(rmin)?;
    } else if mapped(range_db) {
        let raw = s.ask_playback_db_vol(alsa::mixer::MilliBel(pos_to_db(pos, range_db)), alsa::Round::Floor)?;
        s.set_playback_volume_all(raw.clamp(rmin, rmax))?;
    } else {
        s.set_playback_volume_all(rmin + ((rmax - rmin) as f64 * pos).round() as i64)?;
    }
    if s.has_playback_switch() {
        s.set_playback_switch_all(if l.muted { 0 } else { 1 })?;
    } else if l.muted {
        s.set_playback_volume_all(rmin)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_tool_output() {
        assert_eq!(parse_wpctl("Volume: 0.40\n").unwrap(), Level { volume: 40, muted: false });
        assert_eq!(parse_wpctl("Volume: 1.00 [MUTED]\n").unwrap(), Level { volume: 100, muted: true });
        assert!(parse_wpctl("nonsense").is_err());
        assert_eq!(parse_pactl_volume("Volume: front-left: 26214 /  40% / -23.88 dB,   front-right: 26214 /  40% / -23.88 dB\n").unwrap(), 40);
    }

    #[test]
    fn cards_and_mapping() {
        assert_eq!(alsa_card("alsa:hw:CARD=PCH,DEV=0").as_deref(), Some("hw:CARD=PCH"));
        assert_eq!(alsa_card("hw:1,0").as_deref(), Some("hw:1"));
        assert_eq!(alsa_card("alsa:hw:CARD=PCH,DEV=3"), None, "HDMI devices aren't on the card mixer");
        assert_eq!(alsa_card("alsa:front:CARD=PCH,DEV=0"), None);
        let r = (-6000, 0); // -60..0 dB
        for p in [0.0, 0.1, 0.5, 0.9, 1.0] {
            assert!((db_to_pos(pos_to_db(p, r), r) - p).abs() < 0.01, "{p}");
        }
        assert_eq!(pos_to_db(1.0, r), 0);
        assert!(pos_to_db(0.5, r) > -2000 && pos_to_db(0.5, r) < -1000, "half is about -15 dB, not -30 dB: {}", pos_to_db(0.5, r));
        assert!(mapped(r) && !mapped((-1000, 0)));
    }

    #[test]
    fn fake_mixer_file() {
        let p = std::env::temp_dir().join(format!("hearth-mixer-{}.json", std::process::id()));
        std::fs::write(&p, r#"{"volume": 40}"#).unwrap();
        let m = Mixer::Fake(p.clone());
        assert_eq!(m.get().unwrap(), Level { volume: 40, muted: false });
        m.set(Level { volume: 120, muted: true }).unwrap();
        assert_eq!(m.get().unwrap(), Level { volume: 100, muted: true });
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn control_applies_latest_and_reports_outside_changes() {
        let p = std::env::temp_dir().join(format!("hearth-mixer-ctl-{}.json", std::process::id()));
        std::fs::write(&p, r#"{"volume": 30}"#).unwrap();
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let s2 = seen.clone();
        let (c, first) = Control::start(Mixer::Fake(p.clone()), std::time::Duration::from_millis(20), move |l| s2.lock().unwrap().push(l)).unwrap();
        assert_eq!(first.volume, 30);
        for v in [40, 50, 60] {
            c.set(Level { volume: v, muted: false });
        }
        std::thread::sleep(std::time::Duration::from_millis(150));
        assert_eq!(Mixer::Fake(p.clone()).get().unwrap().volume, 60);
        assert!(seen.lock().unwrap().is_empty(), "own changes aren't reported back");
        std::fs::write(&p, r#"{"volume": 22, "muted": true}"#).unwrap(); // someone turns the knob
        std::thread::sleep(std::time::Duration::from_millis(150));
        assert_eq!(seen.lock().unwrap().as_slice(), &[Level { volume: 22, muted: true }]);
        drop(c);
        let _ = std::fs::remove_file(p);
    }
}
