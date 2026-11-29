# Plan: playback fine-tuning (delay per speaker, loudness-matched EQ)

Status: **planned** (2026-11-29)

## Context
From your list of ideas (cluster B), two things:
1. **Delay per zone:** quick reactions where the network allows it, and a big buffer where
   speakers stutter.
2. **Loudness when the EQ changes:** switching an EQ on, changing a preset, or a room
   correction shouldn't make the music quieter (or louder).

**Your decisions (2026-11-29):**
- **Delay: per speaker, with an "Auto" mode.**
  - Each speaker gets **Fast / Balanced / Stable / Auto / custom ms**.
  - "Auto" starts small and grows when that speaker stutters. Hearth already counts dropouts
    per output. It shrinks again after a stable while.
  - **A group uses the largest buffer of its members,** so grouping and ungrouping need no
    extra settings.
- **Loudness: matched, with a limiter.**
  - Hearth works out how much louder (or quieter) an EQ makes typical music, weighted like
    human hearing, and compensates exactly that. So EQ on/off sounds equally loud.
  - Where that would clip, a transparent peak limiter catches the rare peaks, instead of
    everything being turned down.

**Where things stand:**
- **Buffers are global settings** (`hearth.toml`):
  - `lead_ms` = 400: decode to playback, for Hearth's own outputs (local cards, bridges,
    Android, endpoints);
  - `network_buffer_ms` = 8000: how far ahead zones made only of network speakers (Sonos/UPnP,
    MPD, Cast, HA players) get audio, so their own buffer rides out Wi-Fi stalls;
  - `browser_buffer_ms` = 3000: browser zones.
  - **Effect:** pause, stop and skip already react at once (the buffered audio is dropped).
    But volume and EQ changes are heard only after the buffer: up to 8 s on network speakers.
  - **Dropouts are counted:** per output, in `SinkStats.interruptions` (stream restarts, the
    Sonos watchdog's restarts), the bridges' underrun reports and the playback health view.
- **EQ** (`src/eq.rs`): `auto_preamp` lowers the preamp by the curve's highest boost, so a boost
  can never clip. As a result, any boost makes everything quieter by that amount, though the
  music sounds only a little louder.
- **Room correction** (`src/correction/`): automatic headroom does the same, using the chain's
  largest boost. Clipping is detected on the float signal.
- **Group sync** (`delay_plan`, devsync): already lines outputs up by their latencies. A larger
  buffer or a limiter's lookahead has to be counted there.

## Design

### Buffer per speaker
- **The setting:** per output, in Settings → Devices (speaker page) and the zone panel's speaker
  menu: `fast | balanced | stable | auto | <ms>`. The default is **balanced** for every speaker,
  which equals today's values, so nothing changes until you choose.

  | Kind | Fast | Balanced (today) | Stable | Auto range |
  |---|---|---|---|---|
  | Hearth outputs (local card, bridge, endpoint, Android) | 150 ms | 400 ms | 1000 ms | 150–2000 ms |
  | Network speakers (Sonos/UPnP, MPD, Cast, HA) | 2 s | 8 s | 15 s | 2–20 s |
  | Browser | 1 s | 3 s | 6 s | 1–8 s |

  The global config keys stay as the "balanced" values, so existing configs keep working.
- **Zones and groups:**
  - a zone uses the largest buffer among its Hearth outputs, and the largest among its network
    speakers, for how far ahead they get audio;
  - grouping takes the members' largest; ungrouping goes back to each speaker's own;
  - group sync counts the difference, as it does today for latency.
  - Phase 1 first checks exactly how mixed zones (Hearth outputs plus network speakers) use
    `lead_ms` and `network_buffer_ms` today, and keeps that behaviour for the defaults.
- **Applying a change:**
  - **A smaller buffer** takes effect at the next track or the next start, never cutting the
    audio short.
  - **A larger buffer** takes effect the same way, or at once with a short rebuffer if the
    zone is stopped.
  - The page says "from the next track".
- **"Auto":**
  - starts at the range's low end;
  - **Grows** on a dropout of that speaker: a stream restart, an underrun report from a bridge,
    or a watchdog restart. It grows by about ×1.5, at most once a minute, up to the range's top.
  - **Shrinks** after 30 minutes of playback without a dropout, by one step (÷1.25), never
    below the low end.
  - The current value is remembered per speaker across restarts, so a stuttery Wi-Fi speaker
    doesn't start from scratch every day.
  - Changes are applied at track boundaries, as above. Each change is logged (debug) and shown:
    "Auto: 600 ms, raised after 2 dropouts at 21:14".
- **Reaction time:** the speaker page and the signal path say how long until volume and EQ
  changes are heard ("changes are heard after about 8 s"), so the trade-off is visible.
- **API:** `GET`/`PUT /api/outputs/{id}/buffer` (mode, ms, auto's current value and history).
  Changing it needs the Settings ability.

### Loudness-matched EQ
- **What "equally loud" means:** the loudness change of an EQ curve is computed against a
  **reference music spectrum** (pink noise tilted −3 dB/octave above ~1 kHz, close to the
  average spectrum of popular music), **weighted with the K-weighting of ITU-R BS.1770** (the
  LUFS weighting):

  ΔL = 10·log10( Σ W(f)·S(f)·|H(f)|² / Σ W(f)·S(f) )

  over fine log-spaced frequencies, 20 Hz–20 kHz. The compensation is −ΔL, applied as the
  preamp.
  - A +6 dB bass shelf then costs maybe −2 dB, not −6 dB.
  - A cut makes up the lost loudness.
- **Applies to:**
  - **the content EQ:** speaker EQ, album/track EQ assignments, personal EQ (multi-user
    phase 9), presets;
  - **the room correction chain's automatic headroom:** "auto" becomes "matched + limiter".
    So switching correction on/off, or A/B, is a fair, equally loud comparison.
  - Manual headroom stays manual.
- **Modes per EQ and per correction:**
  - **Matched + limiter:** the new default.
  - **Safe:** today's behaviour, lower by the largest boost, no limiter. For purists.
  - **Manual:** fixed preamp.

  Existing saved EQs with `auto_preamp: true` become "matched"; those with a fixed preamp stay
  manual.
- **Switching:** compensation changes ramp over the existing 10 ms crossfade, so they never
  click.

### The peak limiter
- **Where:** at the very end of each output's chain: after content EQ, announcements, room
  correction and speaker setup, and before the output's own format and volume where the
  volume is digital. It runs in f64.
- **How:**
  - **true-peak** (4× oversampled peak detection), ceiling −1 dBTP;
  - lookahead 2 ms, attack within the lookahead, release around 80 ms with smooth recovery;
  - stereo-linked, so the image doesn't shift.
  - Below the ceiling it does nothing: the signal passes **bit-exact** once the gain is back at
    1.0.
- **Off entirely, and bit-perfect,** when nothing in the chain can raise a peak above 0 dBFS:
  no positive gain, no matched compensation above 0 dB, no FIR with gain > 0 dB. Then the
  signal path keeps its "bit-perfect" grade.
- **Its lookahead (2 ms) is reported as latency,** so group sync stays exact, as part A did for
  FIR.
- **Signal path:** the step "Peak limiter" shows how often and how hard it worked, e.g. "active
  0.3 % of the time, at most −1.8 dB". That's better information than today's clip counter,
  which stays for outputs where the limiter is off.

### UI
- **Speaker page and zone panel:** the buffer setting, with its reaction time and Auto's state.
- **EQ windows and Settings → Correction:** the level mode (Matched + limiter / Safe / Manual),
  the computed compensation ("−2.1 dB to stay equally loud"), and a small "limiter worked"
  note when it did.
- **Signal path:** Buffer, Loudness matching and Peak limiter as steps.

## Phases (each committed when you say so)

0. **Housekeeping.** Save this plan as `plan/playback-tuning.md`.

1. **Buffer per speaker (fixed modes).**
   - First, a check of how zones use `lead_ms` and `network_buffer_ms` today, especially mixed
     zones. The result goes into this plan.
   - The per-output setting (fast/balanced/stable/ms) and its storage.
   - The zone and group largest-member rule. Changes applied at track boundaries. Group sync
     counts the buffers.
   - `GET`/`PUT /api/outputs/{id}/buffer`, the speaker page and zone panel UI, the reaction-time
     hint, a signal path step.
   - **Tests:**
     - unit tests for the rule;
     - API suite: modes, groups, the change applied at the next track;
     - the netbuffer suite with a fast and a stable setting on the fake renderer (audio ahead
       matches);
     - group sync still within its tolerances;
     - UI suite.
     - Silent fake devices only.

2. **Auto mode.**
   - Growing on dropouts (stream restarts, the watchdog, bridge underruns) and shrinking after
     stable time, with the limits, the remembered value and the history shown.
   - **Tests:**
     - **Fake renderer:** `/stall` and `/drop` cause growth, at most once a minute.
     - **Fake bridge:** underrun reports.
     - **Shrinking:** the time is accelerated through a test-only hook.
     - **Restarts:** the value persists across them.

3. **Peak limiter.**
   - The true-peak limiter at the end of each output's chain, with the bypass and bit-perfect
     rule, its latency in group sync, and its stats in the signal path.
   - **Tests:**
     - **Unit:** the ceiling is never exceeded on test signals (sines, square bursts,
       inter-sample peaks); below the ceiling it's bit-exact; release is smooth (no
       discontinuities); the latency is reported.
     - **Suite:** a boosted EQ on a virtual output never exceeds −1 dBTP, and the stats show
       up.

4. **Loudness-matched EQ.**
   - ΔL against the K-weighted reference spectrum for EQ curves and the correction chain.
   - The modes (Matched + limiter default / Safe / Manual), and migration of saved EQs.
   - The UI showing the compensation.
   - **Tests:**
     - **Unit:** flat gives 0 dB; known shelves and peaks give expected ΔL within 0.2 dB; cuts
       compensate upward.
     - **Suite:** pink noise through EQ on/off measured K-weighted at the virtual output is
       within ±0.5 dB.
     - **Correction:** A/B is equally loud too.
     - **Migration:** of old settings.

5. **Documentation.** docs/playback.md (buffers, Auto, reaction time), docs/eq.md (loudness
   matching, modes), docs/room-correction.md (matched headroom, limiter), docs/speakers.md;
   docs-after-plans.

## Critical files
- **New:** `src/buffering.rs` (per-output settings, Auto), `src/correction/limiter.rs`,
  `src/loudness.rs` (K-weighting, reference spectrum, ΔL).
- **Changed:**
  - `src/zone/player.rs`, `src/zone/mod.rs` (buffers per zone from members, limiter at the
    chain end);
  - `src/output/*` (stream-ahead amounts per output);
  - `src/eq.rs`, `src/eqassign.rs` (modes, compensation);
  - `src/correction/mod.rs` (headroom modes);
  - `src/output/mod.rs` (delay_plan with buffers and limiter latency);
  - `src/signalpath.rs`, `src/api.rs`;
  - `web/app.js` (speaker page, zone panel, EQ windows, Correction);
  - `hearth.example.toml`.

## Verification
- **Tests:** unit and suite tests per phase as listed, plus the full `tests/run.sh` after each
  phase. CI runs the fast suites on every push.
- **Silent only:** virtual and null outputs only; no real speakers, and no volume changes on
  them.
- **The real check is yours:**
  - a Wi-Fi Sonos on "Auto";
  - a wired bridge on "Fast";
  - an EQ preset switched on and off: it should sound equally loud.
