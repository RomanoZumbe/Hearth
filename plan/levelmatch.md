# Plan: matching a Sonos stereo pair's sides by measuring (level match)

Status: **done** (2026-12-06): phases 1–5; tests levelmatch, levelmatchgui, the dsp unit tests

## Context
A Sonos stereo pair now has speaker levels (Settings → Sonos: Left/Right, 0–100, Sonos'
channel volumes LF/RF under the pair's volume; commit c006bc6). Set by ear, they're a guess.
The user wants an optional correction: measure both sides with the phone at the listening seat,
and Hearth sets the levels so both are perceived as equally loud.

Decided with the user: the result goes into the **Sonos levels** (so it also applies to what the
Sonos app plays), not Hearth's own per-channel trim. Sonos' level scale isn't in dB, so Hearth
measures again after each change and refines.

## How it works
- It's part of the **Room correction plugin** (a real plugin: WASM backend + web part), which
  already plays sweeps per channel through the core (`outputs.test_signal`), records this
  browser's microphone (the phone) and analyses the response.
- **Loudness of a side:** from that side's measured response (same seat, same phone), a
  perceptual band level: power average from 200 Hz to 6 kHz, weighted like K-weighting's
  high shelf (the ear's sensitivity), so room modes in the bass and the phone's treble don't
  decide it. Both sides are measured with the same microphone at the same spot, so the phone's
  own colouring cancels in the difference.
- **Difference → levels:** the louder side is turned down; the quieter side stays where it is
  (normally 100). Sonos' steps aren't fixed dB, so:
  1. measure left and right (two sweeps);
  2. set the louder side by an estimate (about 0.5 dB per step);
  3. measure that side again; with the two points, a secant gives the next step;
  4. stop when the sides are within 0.5 dB, after 3 corrections at most, or when the level
     would go below 50 (something else is wrong then: the seat, a blocked speaker). The page
     says what it reached.
- **Undo:** the levels before the match are kept; "Back to before" restores them.

## Phases
1. **Core:** a host function `hearth_pair_levels(output, action, body)` for plugins with the
   `outputs.correction` permission (its description now names the pair levels too): "get" →
   `{pair: {name, left, right}, levels}` or `{pair: null}` for a speaker that isn't a Sonos pair;
   "put" `{left, right}` → sets them (as `PUT /api/sonos/pair/levels`). The plugin host gets the
   UPnP handle for it. The measuring recording window adds the speaker's known delay, so a
   Sonos speaker's 2–3 s start delay can't cut off the end of the sweep.
2. **Plugin backend:** `GET /pair?output=` (whether the speaker is a pair, its levels);
   `POST /levels/compare {left, right}` (two measurement ids → each side's band level and the
   difference in dB); `POST /levels/next {output, history}` → the next levels to try (estimate,
   then secant), or done/stuck; `PUT /pair/levels` (through the host function).
3. **Plugin web part:** "Match left and right" on the Measure page when the picked speaker is a
   Sonos pair: confirm, measure left, measure right, show the difference, correct, measure
   again, until done; each step said on the page; the result with "Back to before".
4. **Settings → Sonos:** under the pair's Speaker levels, "Match with a measurement…" opens the
   plugin on that pair (when the plugin is on; otherwise a hint where to switch it on).
5. **Tests and docs:** an API test against the fake Sonos with simulated recordings whose
   loudness follows the fake's channel volumes through a non-linear curve (the match must
   converge within 0.5 dB); unit tests for the band level and the secant; a GUI check of the
   flow; docs (room correction, speakers).

## Not in this plan
- Matching non-Sonos speakers (bridges, sound cards): Hearth's per-channel level trim exists and
  could take the same measurement later.
- Measuring with the Android app's microphone (the phone's browser over HTTPS works).

## Safety
Sweeps play only when the person starts them and confirms the level, under the core's limits
(−20 dBFS at most, the speaker alone in its zone). Tests use the fake Sonos only; nothing is
played on or changed on the real speakers.
