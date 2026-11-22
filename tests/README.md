# Tests

`tests/run.sh` runs the unit tests and then API and UI suites against real Hearth servers.
Everything is silent and isolated: virtual outputs, fake MPD/Sonos/streaming services
(`fakes/`), generated sine-tone libraries (`gen_music.sh`), UPnP limited to the fakes, no MPD
discovery, no sound cards.

```sh
tests/run.sh                 # all offline suites
tests/run.sh zones eq        # selected suites
ONLINE=1 tests/run.sh        # adds suites that query MusicBrainz/Wikipedia (public test album only)
```

Needs cargo, node (jsdom is installed into `tests/ui/node_modules` on the first run), python3
and ffmpeg. Logs and generated music go to `$HEARTH_TEST_DIR` (default `$TMPDIR/hearth-tests`).

- `ui/*.mjs`: the real web client (`web/app.js`) in jsdom; shared helpers in `ui/lib.mjs`
  (`HEARTH_URL` selects the server).
- `api/*`: HTTP/WebSocket-level checks (MPD output, volume ranges, live inputs, EQ + spectrum,
  persistence across restarts, access key, library/playlists, timers/alarms, calibration, Cast,
  endpoint formats incl. FLAC through a real `hearth-endpoint` (the bridge's single-card alias) on
  ALSA's null device, bridges with a Python fake bridge (`bridge`) and the real `hearth-bridge`
  with virtual devices only (`bridgeprog`, `volume`, `parity`)).
- `HEARTH_FAKE_DEVICES=<file.json>` gives the server (and the bridge) virtual sound cards and
  inputs instead of real ones (`inputs`, `inputsgui` suites); virtual inputs send an inaudible
  test pattern that the tests check sample by sample.
- `fakes/*`: fake bridge (`fake_bridge.py`), fake MPD player, Sonos household, TIDAL/Spotify/radio APIs, a UPnP renderer and a
  Google Cast device (TLS with a throwaway self-signed certificate, made with openssl).

Needs openssl for the Cast suite.
