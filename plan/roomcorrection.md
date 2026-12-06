# Plan: room correction and speaker setup

Status: **done** (2026-11-29): part A (phases 1–3, the core chain) and part B (phases 4–7 and 9, the Room correction plugin) built; phase 8 (generated FIR) and the Android microphone left for later. (Restructured 2026-11-28 for the plugin system: part A core, part B plugin.)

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

## Core and plugin (restructured 2026-11-28)
The design above stays. What changes is where each part lives (see `plan/plugins.md`, "Audio
processing stages and importers").

- **Part A, core: the DSP chain.**
  - It runs on every audio block of every output, feeds group sync and the signal path, and
    must never depend on a plugin being on. So it is core.
  - It is built as a **general per-output chain with stage slots**, not a fixed room-correction
    path: headroom → *correction stages* (PEQ, FIR) → *speaker setup* (crossover, level,
    polarity, delay) → clip detection.
  - Stages register in a stage registry and report their latency. Later stages (crossfeed,
    loudness) slot in the same way.
  - **Its own page:** a simple core page, Settings → Speakers → *Correction and setup*, edits
    the chain by hand: bands, levels, distances, crossover, a FIR file. So the chain is usable
    without the plugin.
- **Part B, built-in plugin "Room correction": everything around the chain.** It is compiled
  into Hearth, can be switched off, and switching it off keeps the chain and its settings
  working. It contains:
  - the measuring engine;
  - the measuring wizard and microphones;
  - targets and EQ fitting;
  - the importers.

  It uses:
  - the plugin system's pages and slots (a *Measure* button on the core page, its own wizard
    page);
  - its own plugin database for measurements, instead of a core table;
  - the permissions `audio.capture` (USB mic) and `outputs.test_signal` (sweeps, pink noise).
    Hearth's hard volume cap for test signals is enforced in the core, not in the plugin.
  - It writes its results into the core chain through the chain's API: generated or imported
    PEQ, FIR files.
- **Order:**
  - Part A has no dependencies and can start any time.
  - Part B needs plugins phases 1–2 (pages, packages, built-in registration) and phase 6
    (plugin databases), plus the two permissions.

## Phases (each committed when you say so)

0. **Housekeeping.** Save this plan. Done: it is in the repo.

### Part A: the core DSP chain (no dependencies)

1. **The chain with stage slots.**
   - A stage registry: each stage has an id, a config, a latency, and per-channel processing in
     f64.
   - The per-output `correction` config and API (`GET/PUT /api/outputs/{id}/correction`).
   - The parametric EQ stage (per-channel bands), manual and automatic headroom, A/B bypass,
     rebuilding at a block boundary with a short crossfade.
   - Float clip detection reported to the signal path. The chain's latency goes into
     `delay_plan`.
   - Settings → Speakers → *Correction and setup* (manual bands).
   - **Tests:**
     - **DSP unit tests:** bypass is bit-exact; per-channel bands; headroom math; clip count;
       stage latency summed.
     - **Other suites:** API suite; jsdom UI suite; layout checks.
     - Silent virtual outputs only.

   **Done, as built (2026-11-28, `6ca7139`):**
   - `src/correction/` (named so because `crate::dsp` is hearth-core's sample conversion):
     the `Correction` config (versioned JSON, table `output_correction`), the stage registry
     `STAGES` (id, slot, factory, largest boost, latency) and the running `Chain`.
   - Headroom, the PEQ stage (up to 20 bands per channel, both or one channel), bypass, the
     10 ms crossfade on every change. A mono stream gets only the bands for both channels: it
     can't tell left from right before the device duplicates it.
   - Clipping: the player already detected it on the float signal; it is now judged after the
     whole chain and counted per output (`clips` in the API, "clipped N times" on the page).
   - The chain's latency comes from the config and is added to `effective_latency_ms`, which
     `delay_plan` uses.
   - The page is a new Settings tab, **Correction**, with a speaker picker (Settings has no
     Speakers tab; each speaker in Settings → Speakers got a *Correction* button). A signal path
     step "Room correction · N bands".
   - Tests: unit tests in `src/correction/mod.rs`; suites `correction` (levels measured at
     the fake MPD speaker) and `correctiongui`.

2. **Speaker setup stages.**
   - Levels, distances/delays (fractional), polarity, routing.
   - LR crossovers and bass management, with the sub on a channel or on another output.
   - Delays go into group sync.
   - Pink-noise test tone, through the core test-signal function: opt-in, level confirmed,
     under the hard cap, never in tests.
   - **Tests:**
     - **Unit:** LR4 mains + sub sum flat; delay accuracy; polarity.
     - **Null-output suite:** the sub on a second output is in sync.
     - **UI suite.**

   **Done, as built (2026-11-28):**
   - `src/correction/speakers.rs`: the role (full range, mains, sub), Linkwitz-Riley
     crossovers LR2/LR4/LR8 as cascaded Butterworth biquads with the exact Q values, routing
     (swap, mono), level and polarity per channel, and distances. Nearer channels are delayed
     with 4-point Lagrange interpolation for fractional samples.
   - **Sub on another output only.** A sub on a third channel of the same card would need the
     sink to open more channels than the stream has, so it isn't built. The sub output gets the
     mono sum low-passed; group it with the mains.
   - The farthest speaker's travel time is the output's acoustic latency, added to its
     effective latency. In a group, the far mains start earlier than a sub next to the seat.
   - **The test signal** (`src/correction/testtone.rs`, `POST/DELETE
     /api/outputs/{id}/test-tone`) is pink noise on one channel or both. Its limits are in the
     core:
     - the level must be confirmed;
     - at most −20 dBFS RMS, with a 1 s fade in;
     - at most 30 s;
     - only on a speaker alone in its zone and idle.

     Tests only check the refusals; it is never played there. The output's volume isn't
     changed by it: the page asks to turn the amplifier down first.
   - The page: a *Speaker setup* section with role, crossover, a row per channel and the test
     signal. A signal path step "Speaker setup".
   - Tests: unit tests (LR4/LR8 sums flat, LR2 flat with one side inverted, sub mono sum,
     delay accuracy to 2e-4 including half a frame, polarity/level/routing, checks);
     `delay_plan` with correction latency; suite `speakersetup` (two null outputs: the far
     mains "Played 10 ms early", the sub not; test signal refusals); `correctiongui` extended.

3. **The convolution stage.**
   - Uniform partitioned FFT convolution (overlap-save; partition size per output, e.g.
     256–1024 frames) in f64.
   - WAV/FLAC impulse responses uploaded on the core page: mono applies to every channel,
     stereo maps L/R.
   - Filters per sample rate: an exact match first, else resampled with its gain kept.
   - Latency reported to group sync. A CPU budget check per output, with a warning.
   - **Tests:** matches direct convolution within 1e-9; latency correct; a long filter on
     several outputs within the budget.

   **Done, as built (2026-11-28):**
   - `src/correction/fir.rs`: uniform partitioned overlap-save in f64. The partition is 256
     frames at 48 kHz, scaled with the rate, so the latency is ~5.3 ms at every rate. Only bins
     0..=P are multiplied, because the signal is real.
   - Filters up to 262,144 taps, mono (every channel) or stereo (L/R). They are converted to
     the stream's rate by band-limited windowed-sinc resampling with the gain kept.
   - The samples are kept as f32 in their own table (`output_fir`); the JSON config only names
     the filter. A config sent from the page re-uses the stored samples, and refuses a filter
     that isn't stored.
   - **Upload:** `PUT /api/outputs/{id}/correction/fir` (WAV/FLAC body, name in
     `x-filename`, up to 16 MB). The filter's peak gain is measured for automatic headroom.
   - **The budget is timed, not estimated.** At upload the filter runs on a quarter second of
     stereo noise at 96 kHz. It is refused when it would take more than 25 % of a core on
     this machine, so the limit fits a Pi as well as a PC.
   - The page: a *Convolution* section (upload or replace, on/off, remove). The signal path
     says "Room correction · convolution".
   - **Tests:**
     - unit tests: matches direct convolution within 1e-9 in uneven chunks, stereo/mono
       mapping, resampling keeps the gain, a 64k-tap stereo filter on four outputs well within
       real time, latency, samples persist;
     - suite `fir` (levels at the fake MPD speaker: a half-gain tap is −6 dB, a 96 kHz filter
       too; off, the page's config, bad and too-long files, removal);
     - `correctiongui` extended.

### Part B: the "Room correction" built-in plugin (after plugins phases 1–2 and 6)

4. **Plugin shell and measuring engine.**
   - The built-in plugin is registered: its page, the *Measure* button slot on the core page,
     and its database.
   - The core gets the `outputs.test_signal` (hard cap) and `audio.capture` permissions.
   - The engine: sweep and inverse filter, detection, deconvolution, windowing, smoothing, mic
     calibration, averaging positions, measurements in the plugin's database.
   - **Tests:**
     - a simulated room: the sweep convolved with a known impulse response (modes, a delay,
       noise);
     - the measured response matches within ±0.5 dB (smoothed);
     - calibration files parsed;
     - switching the plugin off leaves the core chain playing unchanged.

5. **Microphones and the wizard.**
   - Browser mic, USB mic on a bridge or the server (through `audio.capture`), and the phone
     (Android recorder, emulator only).
   - The wizard: pick output → channels → mic → level check → positions → result.
   - **Tests:** a fake mic that "hears" the virtual output through the simulated room (jsdom
     `getUserMedia` stub, a fake bridge input), and a full wizard run.

6. **Targets and fitting.**
   - Targets: flat, tilt, Harman-like, custom editor.
   - PEQ fitting with boost limits.
   - The preview chart (measured / target / predicted).
   - The result written into the core chain's PEQ stage; verify by measuring again.
   - **Tests:**
     - fitting reduces the error in range by a set amount on simulated rooms;
     - boosts stay within the limit and never go into nulls;
     - UI suite and layout checks.

7. **Importers.**
   - Registered in the plugin system's importer registry: REW / Equalizer APO / AutoEQ text
     into PEQ; zip-per-rate and `.cfg` matrix FIR sets into the convolution stage.
   - Each import is shown with its response before it's applied.
   - **Tests:** parser cases (good and bad files), the API, the UI.

8. **Generated FIR (optional).** Phase 6 also generates a FIR correction (mixed phase, bass
   only) for the convolution stage.

9. **Documentation.** `docs/room-correction.md` and docs/README.md updated (docs-after-plans).

**Part B, done as built (2026-11-29):**
- **A real plugin, not a compiled-in one** (the user prefers real plugins for new features):
  `plugins/roomcorrection/` with a WASM backend, its own database (`migrations/`) and a web
  part. The heading above still says "built-in plugin"; the plugin system had grown WASM
  backends, databases and host functions by the time part B was built, so nothing needed to
  be compiled into Hearth except the core's limits.
- **Core (phase 4, `3d44312`):** `outputs.test_signal` (`testtone::start_signal`: the plugin's
  samples scaled to at most −20 dBFS RMS, 10 ms fades, ≤ 30 s, confirmed, a speaker alone in
  an idle zone), `audio.capture` (`correction::record`: ≤ 40 s, mono, one per plugin, never a
  protected input, collected once), and a new `outputs.correction` permission (read/replace a
  speaker's correction, install an impulse response through `correction::fir::install`, the
  same checks as the API). Host functions `hearth_test_signal(_stop)`, `hearth_capture(_take)`,
  `hearth_correction`, SDK modules `test_signal`, `capture`, `correction`. A
  `correction.actions` slot on the Correction page.
- **Engine (phase 4) and fitting (phase 6), `rc-dsp`** (plain Rust, unit tested natively):
  exponential sweep 20 Hz–20 kHz (8 s default, at most 9 s) and Farina inverse; deconvolution
  by FFT (rustfft, f32, both signals packed into one complex transform, the recording cropped to
  the sweep, so it fits the plugin's 64 MB at 2^20 points); the impulse's peak gives the delay; response at 48 points per octave with a
  frequency-dependent window (15 cycles, 5–500 ms) whose fade-in covers only the 1 ms before
  the impulse; fractional-octave smoothing; calibration files (UMIK style, `Sens Factor`);
  power averaging with spread. Targets flat / tilt / Harman-like (approximate) / own points,
  bass lift and treble cut; fitting aligns the level on 200 Hz–2 kHz (median), places peaking
  bands at the worst error with Q from its width, refines them by a short local search, keeps
  cuts ≤ 15 dB and boosts ≤ the limit (3 dB default, 6 max), and finds nulls (6 dB below the
  ±1/3-octave average) up front so no boost is centred there.
- **Microphones and the wizard (phase 5):** the browser's microphone (getUserMedia with echo
  cancellation, noise suppression and gain control off, 48 kHz, uploaded in 4 s pieces) or a
  live input recorded by the core. The wizard: speaker, channel, mic, level (confirmed every
  time), positions, then a list of measurements with their curves, then target and fitting
  with the preview chart and the bands, Apply (replaces that channel's bands; "both" replaces
  all; source "measured"). **Deferred:** the Android app's microphone (the browser path works
  on a phone over HTTPS).
- **Importers (phase 7):** Equalizer APO / REW / AutoEQ text (PK, LS/LSC, HS/HSC, LP, HP,
  `Channel:` lines, `Preamp` shown) with a preview of their response; WAV impulse responses,
  a zip per rate (48 kHz, else the closest) and straight `.cfg` matrices (cross-feeding ones
  are refused), uploaded in parts and installed as the speaker's filter. There is no separate
  importer registry: the importers live in the plugin, which is the only one that needs them
  so far.
- **Phase 8 (generated FIR): not built**, bands only.
- **Tests:** rc-dsp unit tests (a simulated room within ±0.5 dB, the inverse flat within
  ±0.5 dB, fitting halves the error and keeps the limits and stays out of a null, targets,
  calibration parsing, averaging, every importer); core unit tests (the signal's cap, fades
  and length; recording limits); API suite `roomcorrection` (the core's limits (louder than −20 dBFS is refused, not capped), the level at
  the virtual speaker, a simulated room through the browser path within ±0.5 dB, fitting and
  applying, two channels, deleting, a live input recorded by the core, calibration used,
  importing text and a WAV filter, switching off keeps the corrections); UI suite
  `roomcorrectiongui` (the Measure button on the Correction page, the confirmation, a
  simulated mic, the list and chart, fitting and applying, importing).

## Ground rules
- **Silent tests:** virtual and null outputs only. Measurements in tests use simulated rooms, never
  a real speaker or mic.
- **Real measurements are yours:** they happen only when you start them, at a level you confirm.
  Hearth never plays a sweep or noise to the Sonos speakers (Esszimmer, Esszimmer 2, Wohnzimmer)
  in tests or by itself.
- No Roon code; the notes above are behaviour only. File formats are supported for
  interoperability.

## Critical files
- **New, core (part A):** `src/dsp/` (chain, stage registry, headroom, clip detection, PEQ
  stage, `speakers.rs` setup/crossovers/delays, `fir.rs` partitioned convolution).
- **New, plugin (part B):** `src/plugins/builtin/roomcorrection/` (`measure.rs` sweep,
  deconvolution, smoothing, calibration; `fit.rs` targets, PEQ fitting; importers), and its
  web pages registered through the plugin API.
- **Changed:**
  - **Server:** `src/eq.rs` (per-channel bands), `src/zone/player.rs` (chain per output),
    `src/output/mod.rs` (`delay_plan` latency), `src/signalpath.rs`, `src/api.rs`;
  - **Apps and bridge:** `web/app.js` (Correction page, measuring wizard, charts),
    the Android recorder, `crates/hearth-bridge` (mic input for measuring).
- **Tests:** `tests/api/correction.py`, `tests/api/measure.py`, `tests/ui/correction.mjs`,
  `tests/ui/measure.mjs`; unit tests in each new module.
