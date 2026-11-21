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

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct OutputPath {
    pub output_id: String,
    pub name: String,
    pub steps: Vec<Step>,
    /// Rating of the source steps plus this output's steps.
    pub quality: Option<Quality>,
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
}

impl ZonePath {
    pub fn new(source: Vec<Step>, outputs: Vec<(String, String, Vec<Step>)>, clipping: bool) -> Self {
        let outputs: Vec<OutputPath> = outputs
            .into_iter()
            .map(|(output_id, name, steps)| {
                let quality = combine(source.iter().chain(steps.iter()));
                OutputPath { output_id, name, steps, quality }
            })
            .collect();
        let quality = combine(source.iter().chain(outputs.iter().flat_map(|o| o.steps.iter())));
        Self { source, outputs, quality, clipping }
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
            vec![("a".into(), "A".into(), vec![s(Some(Enhanced))]), ("b".into(), "B".into(), vec![s(Some(High))])],
            false,
        );
        assert_eq!(p.outputs[0].quality, Some(Enhanced));
        assert_eq!(p.outputs[1].quality, Some(High));
        assert_eq!(p.quality, Some(High));
    }

    #[test]
    fn codecs() {
        assert!(is_lossless_codec("flac") && is_lossless_codec("pcm_s16le") && is_lossless_codec("alac"));
        assert!(!is_lossless_codec("mp3") && !is_lossless_codec("aac") && !is_lossless_codec("vorbis"));
        assert_eq!(rate_label(44_100), "44.1 kHz");
        assert_eq!(rate_label(96_000), "96 kHz");
    }
}
