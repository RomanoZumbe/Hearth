# Plan: room correction and speaker setup

Status: **planned** (2026-11-26). Self-contained.

## Goal
- **Measure** a speaker in its room and **correct** it towards a target curve.
- **Set the speakers up** properly: level, distance, polarity, and a subwoofer with a crossover.
- **Import** filters made with other tools (REW, Dirac, Acourate and the like).
- It all works per speaker (output), on the server, for every kind of output (local cards,
  bridges, browsers, Sonos/UPnP, MPD, Snapcast).

**Your decisions (2026-11-26):**
- **Measurements:** both — Hearth measures by itself, and it imports filters from other tools.
- **Microphones:** all three — the phone (Android app), a browser mic, and a USB measurement mic on
  a bridge or the server.
- **Correction:** parametric EQ first; convolution (FIR) in a later phase.
- **Speaker correction means:** speaker setup (levels, distances, polarity, subwoofer) and target
  curves.

## What exists already
- **The content EQ:** per speaker, run on the server (`src/eq.rs`). Up to 10 RBJ-cookbook biquads in
  transposed direct form II with f64 state, plus per-album/track EQ (`eqassign.rs`) and presets.
  It stays as it is: that's taste. Correction is a separate layer for the room.
- **Phone measuring:** the latency calibration (`src/calibrate.rs`) plays chirps at known play-at
  times on one output and the app records and reports them. Room measurement reuses that path
  with a sweep and an uploaded recording.
- **Inputs:** the server and bridges can open inputs (`input::open`, HEP capture), which covers a
  USB mic.
- **Signal path** (`signalpath.rs`) shows each step with a quality grade. Group sync
  (`output::delay_plan`, devsync) lines up outputs by their latency.

## How Roon does it (background, from `projects/roon/notes-dsp.md`)
This is a static study of the behaviour only. No Roon code is used.
- **Chain, per output:**
  - headroom → sample-rate conversion → the user's stages (EQ, convolution, crossfeed) →
    speaker level trims → dither to the device's bit depth (the only place clipping is
    detected) → speaker delay and polarity;
  - any change rebuilds the chain;
  - processing is f64.
- **Convolution:**
  - **Files:**
    - a single impulse-response file: mono applies to every channel, N channels map one to one;
    - or a zip with one file per sample rate;
    - or `.cfg` matrix files: rate/channels, delays, then per-IR input and output weights.
  - **Rates:** missing rates are resampled.
  - **Engine:** one big FFT block (not partitioned), with no normalisation.
- **Speaker setup:** level, distance (→ delay at 343.2 m/s) and polarity per channel. **No
  crossovers, no bass management.**
- **No measuring:** in the released product; a hidden, unfinished one has flat/Harman targets.
- **Clipping:** the clip indicator only sees integer outputs; float outputs never report clipping.
  Grouped outputs don't account for DSP delay.

**Hearth does better where Roon is weak:**
- measuring built in;
- real bass management with exact Linkwitz-Riley crossovers;
- partitioned convolution (low latency);
- clipping detected on the float signal for every output;
- automatic headroom;
- DSP delay counted in group sync.

## Design

### The correction chain (per output)
```
decoded audio → content EQ (album/track/speaker EQ, as today)
  → headroom (automatic from the boost the chain can make, or manual)
  → room correction: parametric EQ (generated or imported), later FIR convolution
  → speaker setup: crossover/bass management → per-channel level → polarity → delay
  → clip detection (float, before the output's format) → output
```
- **Storage:** one versioned JSON config per output (`correction` in the settings DB):
  - `enabled`;
  - `headroom` (auto | dB);
  - `peq` (bands, per channel or both);
  - `fir` (later);
  - `speakers` (channels, levels, distances, polarity, sub);
  - `target`, `measurement_id`, `source` (measured | imported | manual).
- **Rebuilding:** a change rebuilds the output's chain at the next block boundary with a short
  crossfade (no restart). Turning correction off and on (A/B) is instant.
- **Processing:** f64 inside, per channel; `EqProcessor` grows per-channel bands.
- **Latency:** each stage reports its added latency (0 for IIR; FIR and sub delays later). The
  output's total goes into `delay_plan`, so grouped speakers stay in sync.
- **Signal path:** shows "Room correction" and "Speaker setup" steps. A clip counter appears at the
  point of the chain where the user can hear it.

### Speaker setup
- **Layout per output:** stereo, or 2.1. 2.1 can mean:
  - a sub on a third channel of the same card;
  - or a sub on **another output** (e.g. a bridge in the same room), kept in sync by group sync.
- **Per channel:**
  - level in dB (−20…+6);
  - distance (cm → delay; the farthest speaker gets 0, fractional samples via a short
    interpolation filter);
  - polarity;
  - routing (swap L/R, mono).
- **Bass management:**
  - Linkwitz-Riley crossover (LR2/LR4/LR8, exact Butterworth Q values; 40–200 Hz, 80 Hz default);
  - the mains get the high-pass (or full range), the sub gets the mono sum low-passed;
  - sub level, distance and polarity, plus an optional sub-only PEQ.
- **Test tones:** pink noise per channel at a level the user confirms, for setting levels with an
  SPL meter (or the measuring mic, which shows dB).

### Measuring
- **Signal:** an exponential (log) sine sweep, 20 Hz–20 kHz, ~8 s, with fade in and out, played on
  one channel of one output at a time.
  - **Level:** Hearth asks first and starts low. The user raises it until the mic level meter
    shows a usable signal; a hard cap on the volume.
  - **Never in tests:** tests only use virtual outputs.
- **Analysis:**
  - find the sweep in the recording by cross-correlation, so the clocks needn't be in sync;
  - deconvolve with the inverse sweep → impulse response → window
    (frequency-dependent, to reduce the room's reflections in the treble);
  - frequency response, smoothed (1/24–1/3 octave and psychoacoustic);
  - the mic's calibration file applied.
- **Several positions:** 3–9 positions around the listening seat, averaged (power average); the
  spread is shown.
- **Results:** stored per output and channel (`measurements` table: response, IR, mic, positions,
  date) to compare before and after.
- **Microphones:**
  - **Phone (Android app):** records through the app (raw audio source, no AGC/noise
    suppression) and uploads the WAV. Optional calibration file for the phone, or a clip-on mic.
  - **Browser:** `getUserMedia` with `echoCancellation`, `noiseSuppression` and
    `autoGainControl` off, over HTTPS. Phone browsers vary, which the app warns about.
  - **USB mic on a bridge or the server:** for example a UMIK-1. It opens like an input, and
    its calibration file is the usual text format (frequency, dB, optional sensitivity line).
    Most accurate.

### Correcting towards a target
- **Targets:**
  - flat;
  - "room curve" (gentle downward tilt, adjustable: dB per decade);
  - a Harman-like in-room target;
  - your own (points in an editor, or imported as text);
  - optional bass lift / treble cut on top.
- **Generating the parametric EQ:**
  - fits up to N bands (default 10 per channel) to (target − measured) in a range (default
    20–500 Hz, room modes; up to 20 kHz if asked);
  - **cuts are free (to −15 dB), boosts are limited** (default +3 dB, never into a deep null);
  - greedy placement plus a short optimiser over freq/gain/Q;
  - each channel gets its own bands, with left and right matched optionally.
- **Preview:** measured, target and predicted curves on one chart, plus the bands, which you can
  edit like the EQ you know.
- **Verify:** measure again with the correction on, and see the result.
- **Headroom:** automatic headroom takes the largest boost of the whole chain, so it can't clip.

### Importing
- **Parametric EQ as text:**
  - REW's filter export and Equalizer APO's `Filter N: ON PK Fc … Gain … Q …` lines, `Preamp`;
  - the AutoEQ `ParametricEQ.txt` format;
  - per channel when the file has `Channel:` lines.
- **FIR:**
  - WAV/FLAC impulse responses: mono applies to every channel, stereo maps L/R;
  - a zip with one per sample rate;
  - `.cfg` matrix files with their IRs (the format the common convolution tools write).
  - Stored right away, applied once phase 7 is in.

## Phases (each committed when you say so)

0. **Housekeeping.** Save this plan.

1. **The correction chain.**
   - The per-output `correction` config and API (`GET/PUT /api/outputs/{id}/correction`).
   - Per-channel PEQ, manual headroom and automatic headroom, A/B bypass, rebuilding without
     restart.
   - Float clip detection reported to the signal path.
   - Settings → Speakers → *Correction* page (manual bands).
   - **Tests:** DSP unit tests (bypass is bit-exact; per-channel bands; headroom math; clip count).
     API suite; jsdom UI suite; layout checks. Silent virtual outputs only.

2. **Speaker setup.**
   - Levels, distances/delays (fractional), polarity, routing.
   - LR crossovers and bass management, with the sub on a channel or on another output.
   - Delays and the chain's latency go into group sync.
   - Pink-noise test tone (opt-in, level confirmed; never in tests).
   - **Tests:**
     - **Unit:** LR4 mains + sub sum flat; delay accuracy; polarity.
     - **Null-output suite:** the sub on a second output is in sync.
     - **UI suite.**

3. **Measuring engine (server).**
   - Sweep and inverse filter, detection, deconvolution, windowing, smoothing, mic calibration,
     averaging positions.
   - `measurements` storage and API.
   - **Tests:**
     - a simulated room: the sweep convolved with a known impulse response (modes, a delay, noise);
     - the measured response matches within ±0.5 dB (smoothed);
     - calibration files parsed.

4. **Microphones.**
   - **Browser:** the measuring wizard in the web app; the mic level meter; upload.
   - **USB mic:** on a bridge or the server, via the input path, with its calibration file.
   - **Phone:** the Android app's recorder, reusing calibrate's flow; tested on the emulator only.
   - The wizard: pick output → channels → mic → level check → positions → result.
   - **Tests:** a fake mic that "hears" the virtual output through the simulated room (jsdom
     `getUserMedia` stub, a fake bridge input), and a full wizard run.

5. **Correction towards a target.**
   - Targets (flat, tilt, Harman-like, custom editor) and the PEQ fitting with boost limits.
   - Preview chart (measured / target / predicted).
   - Apply as the correction; verify by measuring again.
   - **Tests:**
     - fitting reduces the error in range by a set amount on simulated rooms;
     - boosts stay within the limit and never go into nulls;
     - UI suite and layout checks.

6. **Import.**
   - REW / Equalizer APO / AutoEQ text into PEQ.
   - WAV/FLAC/zip/`.cfg` FIR files stored and validated (rate, channels, length), shown with their
     response.
   - **Tests:** parser cases (good and bad files), the API, the UI.

7. **Convolution.**
   - Uniform partitioned FFT convolution (overlap-save; partition size chosen per output,
     e.g. 256–1024 frames) in f64.
   - Filters per sample rate: an exact match first, else the impulse response resampled with its
     gain kept.
   - Latency reported to group sync; a CPU budget check per output, with a warning when it's too
     heavy.
   - Optionally, phase 5 also generates a FIR correction (mixed phase, bass only).
   - **Tests:** matches direct convolution within 1e-9; latency correct; a long filter on several
     outputs within the budget.

## Ground rules
- **Silent tests:** virtual and null outputs only. Measurements in tests use simulated rooms, never
  a real speaker or mic.
- **Real measurements are yours:** they happen only when you start them, at a level you confirm.
  Hearth never plays a sweep or noise to the Sonos speakers (Esszimmer, Esszimmer 2, Wohnzimmer)
  in tests or by itself.
- No Roon code; the notes above are behaviour only. File formats are supported for
  interoperability.

## Critical files
- **New:** `src/correction.rs` (chain, headroom, clip detection), `src/speakers.rs` (setup,
  crossovers, delays), `src/measure.rs` (sweep, deconvolution, smoothing, calibration),
  `src/fit.rs` (targets, PEQ fitting), `src/fir.rs` (partitioned convolution, filter files).
- **Changed:**
  - **Server:** `src/eq.rs` (per-channel bands), `src/zone/player.rs` (chain per output),
    `src/output/mod.rs` (`delay_plan` latency), `src/signalpath.rs`, `src/api.rs`;
  - **Apps and bridge:** `web/app.js` (Correction page, measuring wizard, charts),
    the Android recorder, `crates/hearth-bridge` (mic input for measuring).
- **Tests:** `tests/api/correction.py`, `tests/api/measure.py`, `tests/ui/correction.mjs`,
  `tests/ui/measure.mjs`; unit tests in each new module.
