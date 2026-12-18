# Plan: Haven's film sound on Hearth's speakers (haven-audio)

Status: **phase 1 done** (2026-12-18, branch `haven-audio`); phase 2 is Haven's side (its plan
E21, `docs/PLAN-v2.md` in the Haven repo)

## Context
Haven is the household's video server (films, series, Mediathek). The user wants the sound of
what Haven plays on a TV to come from a Hearth zone ("Ton an Hearth"), with the picture on the
TV kept in step. Haven serves the film's audio track as an address and Hearth plays it like any
other address (`POST /api/zones/{id}/url`). **Hearth is the clock**: Haven reads the zone's
position and moves the picture to it; Hearth itself does nothing special while it plays.

Decided with the user (2026-12-18):
- a film's soundtrack is not listening: it never shows up in History, reports, For you, the
  activity feed or what plugins (Last.fm) are told;
- Haven logs in with an API token the user makes in Hearth (Settings → Account → API tokens);
- delays between a TV and a zone are stored in Haven, per TV and zone, not in Hearth.

## How it works
- `POST /api/zones/{id}/url` takes `history: false` (default `true`). The queue item gets
  `no_history`; the play tracker (`src/plays.rs`) skips items with it, and the route leaves out
  its activity entry. The flag is part of the zone state (`now_playing.no_history`), so apps
  can tell such an item apart, and it stays across restarts like the rest of the queue.
- The zone state carries `position_at_ms` (Unix ms, the server's clock) next to
  `position_ms`: while playing, the position now is `position_ms + (now − position_at_ms)`.
  The player updates `position_ms` at least every 20 ms while it plays, from the frames heard
  (lead and the speakers' buffers included), so the pair is good to a few tens of ms.
- An address can't be sought (it's a stream like radio): Haven seeks by sending the address
  again with the new start in it (`…/audio.flac?start_ms=…`).

## Phases
1. **Hearth (this branch):** `history: false`, `no_history` in the queue item, the tracker and
   activity skip it, `position_at_ms` in the zone state; tests in `tests/api/plays.py`
   (an address with `history: false` leaves no play and no activity entry, one without does;
   the zone state has `position_at_ms`); `docs/api.md`, `docs/history.md`. — done
2. **Haven** (its repository): settings (Hearth address, API token), zone list, the audio
   address, the hand-over with the sync loop, delays per TV and zone, the controls in the web
   app and the Fire TV app.

## Not in this plan
- Live inputs as the clock (a live stream's picture delayed by Hearth's reported delay): later,
  when Haven gets there.
- Hearth's own UI for it: the zone shows the film's title like any address.

## Safety
- Tests stay silent: virtual outputs, the fake radio stream of the test fakes.
- Hearth's real server is never asked to play from a test.
