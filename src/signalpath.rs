//! Signal path: what happens to the audio between the file and each output, step by step,
//! with a quality rating per step and for the whole path.
//!
//! Ratings, from worst to best: `Low` (a lossy source), `High` (a conversion Hearth has to do
//! for the device: resampling, fewer bits, a shared system mixer, software volume),
//! `Lossless` (nothing changed), `Enhanced` (processing the user chose: EQ, ReplayGain, fades).
//! A step without a rating is neutral (information only). The path is as good as its worst
//! step, except that a path that is otherwise lossless and contains processing the user chose
//! counts as `Enhanced`. Hearth's own design; the rule is the common-sense one ("show every
//! change honestly; distinguish what you asked for from what the device needed").

use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Quality {
    Low,
    High,
    Lossless,
    Enhanced,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Step {
    /// What kind of step: source, replaygain, fade, volume, eq, resample, channels, bits,
    /// mixer, transport, delay, buffer, output.
    pub kind: &'static str,
    /// `None`: neutral (information only).
    pub quality: Option<Quality>,
    pub label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

impl Step {
    pub fn new(kind: &'static str, quality: Option<Quality>, label: impl Into<String>) -> Self {
        Self { kind, quality, label: label.into(), detail: None }
    }

    pub fn detail(mut self, d: impl Into<String>) -> Self {
        self.detail = Some(d.into());
        self
    }
}

/// Rating of a whole path; `None` when there are no steps (nothing playing).
pub fn combine<'a>(steps: impl IntoIterator<Item = &'a Step>) -> Option<Quality> {
    let mut any = false;
    let mut min = Quality::Enhanced;
    let mut enhanced = false;
    for s in steps {
        any = true;
        let q = s.quality.unwrap_or(Quality::Lossless);
        enhanced |= q == Quality::Enhanced;
        // Enhanced ranks above Lossless, so the minimum is taken over "Lossless or worse".
        min = min.min(if q == Quality::Enhanced { Quality::Lossless } else { q });
    }
    if !any {
        return None;
    }
    Some(if min == Quality::Lossless && enhanced { Quality::Enhanced } else { min })
}

/// Playback health of one output (not part of the quality rating).
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Health {
    /// Dropouts since playback started (gaps or skips heard on this output).
    pub dropouts: u64,
    pub dropout_ms: f64,
    /// Dropouts in the last 30 seconds.
    pub recent_dropouts: u64,
    /// Network speakers: times the device restarted the stream since playback started.
    pub interruptions: u64,
    pub recent_interruptions: u64,
    /// Measured by the device (rounded); absent when the output doesn't report it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub latency_ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sync_error_ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub buffered_ms: Option<f64>,
    /// Browser speakers: audio is blocked until someone clicks or presses a key on that page.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub needs_gesture: bool,
    /// Advice when dropouts or interruptions are frequent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
}

impl Health {
    /// Everything except the continuously varying measurements.
    pub fn same_counts(&self, o: &Health) -> bool {
        self.dropouts == o.dropouts
            && self.recent_dropouts == o.recent_dropouts
            && self.interruptions == o.interruptions
            && self.recent_interruptions == o.recent_interruptions
            && self.warning == o.warning
            && self.latency_ms.is_some() == o.latency_ms.is_some()
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct OutputPath {
    pub output_id: String,
    pub name: String,
    pub steps: Vec<Step>,
    /// Rating of the source steps plus this output's steps.
    pub quality: Option<Quality>,
    pub health: Health,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ZonePath {
    /// Steps shared by every output (source, ReplayGain, fade).
    pub source: Vec<Step>,
    /// One branch per output of the zone.
    pub outputs: Vec<OutputPath>,
    pub quality: Option<Quality>,
    /// A sample went over full scale in the last moment (after volume and EQ).
    pub clipping: bool,
    /// Dropouts on any output in the last 30 seconds.
    pub recent_dropouts: u64,
    /// Some output has frequent dropouts or interruptions.
    pub warning: bool,
}

impl ZonePath {
    pub fn new(source: Vec<Step>, outputs: Vec<(String, String, Vec<Step>, Health)>, clipping: bool) -> Self {
        let outputs: Vec<OutputPath> = outputs
            .into_iter()
            .map(|(output_id, name, steps, health)| {
                let quality = combine(source.iter().chain(steps.iter()));
                OutputPath { output_id, name, steps, quality, health }
            })
            .collect();
        let quality = combine(source.iter().chain(outputs.iter().flat_map(|o| o.steps.iter())));
        let recent_dropouts = outputs.iter().map(|o| o.health.recent_dropouts + o.health.recent_interruptions).sum();
        let warning = outputs.iter().any(|o| o.health.warning.is_some());
        Self { source, outputs, quality, clipping, recent_dropouts, warning }
    }

    /// Same except for the continuously varying measurements (latency, sync error, buffer).
    pub fn same_except_measurements(&self, o: &ZonePath) -> bool {
        self.source == o.source
            && self.quality == o.quality
            && self.clipping == o.clipping
            && self.recent_dropouts == o.recent_dropouts
            && self.warning == o.warning
            && self.outputs.len() == o.outputs.len()
            && self.outputs.iter().zip(&o.outputs).all(|(a, b)| {
                a.output_id == b.output_id && a.steps == b.steps && a.quality == b.quality && a.health.same_counts(&b.health)
            })
    }
}

/// Health from counters: totals since `base`, a 30 s window, rounded measurements, advice.
pub fn health(
    kind: crate::output::OutputKind,
    now: &crate::output::SinkStats,
    base: &crate::output::SinkStats,
    recent_dropouts: u64,
    recent_interruptions: u64,
) -> Health {
    use crate::output::OutputKind;
    let warning = if now.needs_gesture {
        Some("This browser isn't allowed to play yet: click anywhere in its Hearth page (browsers only start audio after a click or key press there).".to_string())
    } else if recent_dropouts >= 3 {
        Some(match kind {
            OutputKind::Endpoint => "Frequent dropouts on this endpoint. On Wi-Fi, a larger lead_ms in hearth.toml gives it more buffer.".to_string(),
            OutputKind::Browser => "Frequent dropouts in this browser. Keep its tab open (background tabs get less time), or check the Wi-Fi.".to_string(),
            OutputKind::Local => "Frequent dropouts on this sound card. The computer may be too busy, or the device's buffer too small.".to_string(),
            _ => "Frequent dropouts on this output.".to_string(),
        })
    } else if recent_interruptions >= 2 {
        Some("The speaker restarted the stream several times (weak Wi-Fi?). A larger network_buffer_ms in hearth.toml helps.".to_string())
    } else {
        None
    };
    let round = |v: Option<f64>, step: f64| v.map(|x| (x / step).round() * step);
    Health {
        dropouts: now.dropouts.saturating_sub(base.dropouts),
        dropout_ms: (now.dropout_ms - base.dropout_ms).max(0.0).round(),
        recent_dropouts,
        interruptions: now.interruptions.saturating_sub(base.interruptions),
        recent_interruptions,
        latency_ms: round(now.latency_ms, 1.0),
        sync_error_ms: round(now.sync_error_ms, 0.1),
        buffered_ms: round(now.buffered_ms, 10.0),
        needs_gesture: now.needs_gesture,
        warning,
    }
}

/// Codecs whose output is identical to what was recorded.
pub fn is_lossless_codec(short_name: &str) -> bool {
    let n = short_name.to_ascii_lowercase();
    n.starts_with("pcm") || matches!(n.as_str(), "flac" | "alac" | "wavpack" | "ape" | "tta" | "wav" | "aiff")
}

/// Display name for a codec short name.
pub fn codec_label(short_name: &str) -> String {
    let n = short_name.to_ascii_lowercase();
    match n.as_str() {
        "flac" => "FLAC".into(),
        "alac" => "ALAC".into(),
        "mp3" | "mp2" | "mp1" => n.to_uppercase(),
        "aac" => "AAC".into(),
        "vorbis" => "Ogg Vorbis".into(),
        "opus" => "Opus".into(),
        "wavpack" => "WavPack".into(),
        "ape" => "Monkey's Audio".into(),
        _ if n.starts_with("pcm") => "PCM (WAV/AIFF)".into(),
        _ => short_name.to_string(),
    }
}

pub fn rate_label(rate: u32) -> String {
    if rate % 1000 == 0 {
        format!("{} kHz", rate / 1000)
    } else {
        format!("{:.1} kHz", rate as f64 / 1000.0)
    }
}

pub fn channels_label(ch: u16) -> String {
    match ch {
        1 => "mono".into(),
        2 => "stereo".into(),
        n => format!("{n} channels"),
    }
}

/// Step for resampling done because a device can't take the source rate.
pub fn resample_step(from: u32, to: u32) -> Step {
    Step::new("resample", Some(Quality::High), format!("Resample {} → {}", rate_label(from), rate_label(to)))
        .detail("windowed-sinc resampler; the device doesn't accept the source rate")
}

/// Step for changing the channel count.
pub fn channels_step(from: u16, to: u16) -> Step {
    let label = match (from, to) {
        (1, 2) => "Mono → stereo".to_string(),
        (f, 2) if f > 2 => format!("Downmix {f} → 2 channels"),
        (f, t) => format!("{f} → {t} channels"),
    };
    Step::new("channels", Some(Quality::High), label).detail("the device needs a different channel layout")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(q: Option<Quality>) -> Step {
        Step::new("x", q, "x")
    }

    #[test]
    fn combining() {
        use Quality::*;
        assert_eq!(combine(&[]), None);
        assert_eq!(combine(&[s(Some(Lossless)), s(None)]), Some(Lossless));
        assert_eq!(combine(&[s(Some(Lossless)), s(Some(Enhanced))]), Some(Enhanced));
        assert_eq!(combine(&[s(Some(Enhanced)), s(Some(High))]), Some(High));
        assert_eq!(combine(&[s(Some(Low)), s(Some(Enhanced))]), Some(Low));
        assert_eq!(combine(&[s(None)]), Some(Lossless));
        let p = ZonePath::new(
            vec![s(Some(Lossless))],
            vec![("a".into(), "A".into(), vec![s(Some(Enhanced))], Health::default()), ("b".into(), "B".into(), vec![s(Some(High))], Health::default())],
            false,
        );
        assert_eq!(p.outputs[0].quality, Some(Enhanced));
        assert_eq!(p.outputs[1].quality, Some(High));
        assert_eq!(p.quality, Some(High));
    }

    #[test]
    fn health_counts() {
        use crate::output::{OutputKind, SinkStats};
        let base = SinkStats { dropouts: 5, dropout_ms: 100.0, ..Default::default() };
        let now = SinkStats { dropouts: 8, dropout_ms: 160.4, latency_ms: Some(23.46), sync_error_ms: Some(0.04), buffered_ms: Some(412.0), ..Default::default() };
        let h = health(OutputKind::Endpoint, &now, &base, 3, 0);
        assert_eq!((h.dropouts, h.dropout_ms, h.latency_ms, h.sync_error_ms, h.buffered_ms), (3, 60.0, Some(23.0), Some(0.0), Some(410.0)));
        assert!(h.warning.unwrap().contains("lead_ms"));
        // An endpoint that reconnected starts its counters again: never negative.
        let h = health(OutputKind::Endpoint, &SinkStats::default(), &base, 0, 0);
        assert_eq!((h.dropouts, h.warning), (0, None));
        assert!(health(OutputKind::Upnp, &SinkStats { interruptions: 2, ..Default::default() }, &SinkStats::default(), 0, 2).warning.unwrap().contains("network_buffer_ms"));
    }

    #[test]
    fn codecs() {
        assert!(is_lossless_codec("flac") && is_lossless_codec("pcm_s16le") && is_lossless_codec("alac"));
        assert!(!is_lossless_codec("mp3") && !is_lossless_codec("aac") && !is_lossless_codec("vorbis"));
        assert_eq!(rate_label(44_100), "44.1 kHz");
        assert_eq!(rate_label(96_000), "96 kHz");
    }
}
