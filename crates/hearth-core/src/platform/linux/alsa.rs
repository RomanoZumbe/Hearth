//! ALSA: which cpal devices are shown and how they are named, and the volume controls (the
//! card's ALSA mixer for direct `hw:` cards, the system volume through `wpctl` or `pactl` for
//! the `default` device).
//!
//! Levels are 0–100 on a loudness-like scale: ALSA mixers with a wide dB range use the same
//! "mapped volume" idea as desktop mixers (cubic-ish), narrow ones the raw steps; `wpctl` and
//! `pactl` percentages are already on such a scale. Cards without a usable control (HDMI, many
//! USB DACs) keep Hearth's software volume.

use std::collections::HashSet;
use std::process::{Command, Stdio};
use std::sync::Arc;

use anyhow::{Context, Result, anyhow, bail};

use crate::mixer::Level;
use crate::platform::cpal_audio::Naming;
use crate::platform::{Mixer, VolumeControl};
use crate::signal::{Quality, Step};

// ---------- names ----------

pub struct AlsaNaming;

impl Naming for AlsaNaming {
    fn wanted(&self, id: &str, all: bool) -> bool {
        wanted(id, all)
    }

    fn output_name(&self, id: &str, described: &str) -> String {
        let name = tidy_name(described);
        if id == "alsa:default" { format!("System Output ({name})") } else { name }
    }

    fn input_name(&self, id: &str, described: &str) -> String {
        let name = tidy_name(described);
        if id == "alsa:default" {
            // ALSA describes the default PCM as an output ("Default ALSA Output (currently
            // PipeWire Media Server)"); as an input it's the system mixer's default source.
            if name.contains("PipeWire") { "System Input (PipeWire)".into() } else { "System Input".into() }
        } else {
            name
        }
    }

    fn duplicates(&self, ids: &[&str]) -> HashSet<String> {
        let all: HashSet<&str> = ids.iter().copied().collect();
        ids.iter().filter(|id| named_twin(id, "/proc").is_some_and(|t| all.contains(t.as_str()))).map(|s| s.to_string()).collect()
    }

    fn direct(&self, id: &str) -> bool {
        id.contains(":hw:") || id.starts_with("hw:")
    }

    fn route_step(&self, id: &str) -> Step {
        if self.direct(id) {
            Step::new("mixer", None, "Direct hardware access").detail("exclusive: no system mixer in between")
        } else {
            Step::new("mixer", Some(Quality::High), "System mixer").detail("shared output (PipeWire, PulseAudio or an ALSA plugin) may resample or mix; Hearth can't guarantee it's unchanged")
        }
    }
}

/// Whether an ALSA PCM is shown by default: direct hardware (`hw:`, exclusive and bit-perfect)
/// and the shared system mixer (`default`). Plugin aliases (front, surround51, plughw, ...)
/// are hidden unless `all` is set.
fn wanted(id: &str, all: bool) -> bool {
    all || id == "alsa:default" || id.starts_with("alsa:hw:") || !id.starts_with("alsa:")
}

/// ALSA lists some cards twice, by name (`hw:CARD=Headphones,DEV=0`) and by number
/// (`hw:CARD=0,DEV=0`; seen on Raspberry Pis). The numbered id's named twin, from
/// `<proc>/asound/card<N>/id`: the name is the stable one (numbers can change between boots).
fn named_twin(id: &str, proc_root: &str) -> Option<String> {
    let rest = id.strip_prefix("alsa:hw:CARD=")?;
    let (card, dev) = rest.split_once(',')?;
    if card.is_empty() || !card.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let name = std::fs::read_to_string(format!("{proc_root}/asound/card{card}/id")).ok()?;
    let name = name.trim();
    (!name.is_empty()).then(|| format!("alsa:hw:CARD={name},{dev}"))
}

/// A readable sound card name from ALSA's "card, device" description:
/// * "bcm2835 Headphones, bcm2835 Headphones" → "bcm2835 Headphones" (the name repeated);
/// * "vc4-hdmi, MAI PCM i2s-hifi-0" → "HDMI" ("vc4-hdmi-1, …" → "HDMI 2");
/// * "snd_rpi_hifiberry_dac, HifiBerry DAC HiFi pcm5102a-hifi-0" → "HifiBerry DAC HiFi" (a
///   driver id first: the device part, without its technical tail like "pcm5102a-hifi-0").
///
/// Names that are already readable ("HDA Intel PCH, ALC897 Analog") stay as they are.
fn tidy_name(name: &str) -> String {
    let Some((a, b)) = name.split_once(", ") else { return name.to_string() };
    if a == b {
        return a.to_string();
    }
    if a.to_ascii_lowercase().contains("hdmi") && !a.contains(' ') {
        return match a.rsplit(['-', 'i']).next().and_then(|n| n.parse::<u32>().ok()) {
            Some(n) if a.ends_with(char::is_numeric) => format!("HDMI {}", n + 1),
            _ => "HDMI".to_string(),
        };
    }
    // a driver id (no spaces, lower case, digits, _ and -) before the readable part
    let driver_id = !a.is_empty() && a.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-');
    if driver_id {
        let technical = |w: &str| {
            let mut parts = w.split('-');
            let last = parts.next_back().unwrap_or("");
            w.contains('-') && !last.is_empty() && last.chars().all(|c| c.is_ascii_digit()) && w.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        };
        let mut words: Vec<&str> = b.split_whitespace().collect();
        while words.last().is_some_and(|w| technical(w)) {
            words.pop();
        }
        if !words.is_empty() {
            return words.join(" ");
        }
    }
    name.to_string()
}

// ---------- volume ----------

/// The volume controls of ALSA cards and the system volume.
pub struct AlsaVolume;

impl VolumeControl for AlsaVolume {
    fn find(&self, dev_id: &str) -> Option<Arc<dyn Mixer>> {
        let m = match dev_id {
            "default" | "alsa:default" | "alsa:pipewire" | "alsa:pulse" => {
                if command_works("wpctl", &["get-volume", "@DEFAULT_AUDIO_SINK@"]) {
                    LinuxMixer::Wpctl
                } else if command_works("pactl", &["get-sink-volume", "@DEFAULT_SINK@"]) {
                    LinuxMixer::Pactl
                } else {
                    return None;
                }
            }
            id => {
                let card = alsa_card(id)?;
                let element = alsa_element(&card)?;
                LinuxMixer::Alsa { card, element }
            }
        };
        Some(Arc::new(m))
    }
}

/// A card's volume control on Linux.
#[derive(Debug, Clone, PartialEq)]
enum LinuxMixer {
    /// ALSA simple mixer element on a card (`hw:CARD=…`).
    Alsa { card: String, element: String },
    /// System output volume through PipeWire's `wpctl`.
    Wpctl,
    /// System output volume through PulseAudio's `pactl`.
    Pactl,
}

/// Element names tried in order on a card.
const ELEMENTS: [&str; 6] = ["Master", "PCM", "Speaker", "Headphone", "Digital", "Playback"];

impl Mixer for LinuxMixer {
    fn describe(&self) -> String {
        match self {
            LinuxMixer::Alsa { element, .. } => format!("card mixer “{element}”"),
            LinuxMixer::Wpctl => "system volume (PipeWire)".into(),
            LinuxMixer::Pactl => "system volume (PulseAudio)".into(),
        }
    }

    fn is_system(&self) -> bool {
        matches!(self, LinuxMixer::Wpctl | LinuxMixer::Pactl)
    }

    fn get(&self) -> Result<Level> {
        match self {
            LinuxMixer::Alsa { card, element } => alsa_get(card, element),
            LinuxMixer::Wpctl => parse_wpctl(&run("wpctl", &["get-volume", "@DEFAULT_AUDIO_SINK@"])?),
            LinuxMixer::Pactl => {
                let vol = parse_pactl_volume(&run("pactl", &["get-sink-volume", "@DEFAULT_SINK@"])?)?;
                let muted = run("pactl", &["get-sink-mute", "@DEFAULT_SINK@"])?.contains("yes");
                Ok(Level { volume: vol, muted })
            }
        }
    }

    fn set(&self, l: Level) -> Result<()> {
        let v = l.volume.min(100);
        match self {
            LinuxMixer::Alsa { card, element } => alsa_set(card, element, Level { volume: v, muted: l.muted }),
            LinuxMixer::Wpctl => {
                run("wpctl", &["set-volume", "@DEFAULT_AUDIO_SINK@", &format!("{:.2}", v as f64 / 100.0)])?;
                run("wpctl", &["set-mute", "@DEFAULT_AUDIO_SINK@", if l.muted { "1" } else { "0" }])?;
                Ok(())
            }
            LinuxMixer::Pactl => {
                run("pactl", &["set-sink-volume", "@DEFAULT_SINK@", &format!("{v}%")])?;
                run("pactl", &["set-sink-mute", "@DEFAULT_SINK@", if l.muted { "1" } else { "0" }])?;
                Ok(())
            }
        }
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
    fn numbered_cards_and_names() {
        let root = std::env::temp_dir().join(format!("hearth-proc-{}", std::process::id()));
        std::fs::create_dir_all(root.join("asound/card0")).unwrap();
        std::fs::write(root.join("asound/card0/id"), "Headphones\n").unwrap();
        let r = root.to_str().unwrap();
        assert_eq!(named_twin("alsa:hw:CARD=0,DEV=0", r).as_deref(), Some("alsa:hw:CARD=Headphones,DEV=0"));
        assert_eq!(named_twin("alsa:hw:CARD=Headphones,DEV=0", r), None, "already named");
        assert_eq!(named_twin("alsa:hw:CARD=3,DEV=0", r), None, "no such card");
        assert_eq!(named_twin("alsa:default", r), None);
        assert_eq!(tidy_name("bcm2835 Headphones, bcm2835 Headphones"), "bcm2835 Headphones");
        assert_eq!(tidy_name("vc4-hdmi, MAI PCM i2s-hifi-0"), "HDMI");
        assert_eq!(tidy_name("vc4-hdmi-1, MAI PCM i2s-hifi-0"), "HDMI 2");
        assert_eq!(tidy_name("vc4hdmi0, MAI PCM i2s-hifi-0"), "HDMI 1");
        assert_eq!(tidy_name("snd_rpi_hifiberry_dac, HifiBerry DAC HiFi pcm5102a-hifi-0"), "HifiBerry DAC HiFi");
        assert_eq!(tidy_name("HDA Intel PCH, ALC897 Analog"), "HDA Intel PCH, ALC897 Analog");
        assert_eq!(tidy_name("HDA NVidia, HDMI 0"), "HDA NVidia, HDMI 0");
        assert_eq!(tidy_name("USB Audio"), "USB Audio");
        assert_eq!(tidy_name("snd_x, pcm-0"), "snd_x, pcm-0", "nothing readable left: unchanged");
        assert!(wanted("alsa:hw:CARD=0,DEV=0", false) && wanted("alsa:default", false) && !wanted("alsa:front:CARD=0,DEV=0", false) && wanted("alsa:front:CARD=0,DEV=0", true));
        let _ = std::fs::remove_dir_all(&root);
    }
}
