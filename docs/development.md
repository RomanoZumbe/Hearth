# Development

## Building

```sh
cargo build --release       # server and bridge
cargo test                  # unit tests
```

The web app (`web/`) is plain JavaScript, CSS and HTML without a build step: edit and reload.
The server serves it from `web_root` and browsers revalidate it on every load.

Other builds:

| Command | Builds |
|---|---|
| `tools/build_arm64.sh` | Raspberry Pi 3/4/5 (64-bit) server and bridge, in Docker, into `target/arm64/dist/` |
| `tools/build_bridge_portable.sh` | A portable x86-64 bridge |
| `tools/publish_bridge.sh` | Both bridges, published to `bridge_builds` as updates |
| `tools/pi-image/build.sh` | The Raspberry Pi card image (privileged Docker) |
| `cd android && ./gradlew assembleDebug` | The Android app |
| `uv run --with mkdocs-material==9.8.2 mkdocs serve` | The website (`docs/` with `mkdocs.yml`), a preview at http://127.0.0.1:8000 |

The website at [romanozumbe.github.io/Hearth](https://romanozumbe.github.io/Hearth/) is built from
`docs/` by `.github/workflows/pages.yml` on every push to `main` that changes the docs; CI's
checks build it with `--strict`, so a broken link or anchor fails there first. `docs/index.md`
is its landing page, `docs/README.md` its Overview page (`tools/site/hooks.py`), and links that
leave `docs/` go to the files on GitHub. Write links between pages as relative `.md` links, as
before; they work on GitHub and on the website.

## Tests

`tests/run.sh` runs the unit tests and then API and UI suites against real Hearth servers.

```sh
tests/run.sh                 # all offline suites
tests/run.sh zones eq        # selected suites
ONLINE=1 tests/run.sh        # adds suites that query MusicBrainz/Wikipedia (a public test album)
```

- **Silent and isolated:** virtual outputs, generated sine-tone libraries, fake MPD, Sonos,
  Cast, streaming services, bridges and CD drives. UPnP is limited to the fakes; no real sound
  card, speaker or drive is touched.
- **Needs** cargo, node (jsdom is installed into `tests/ui/node_modules` on the first run),
  python3, ffmpeg and openssl. The layout suites use Docker (a headless Chromium image built
  from `tools/ui-shot/`); the arm64 suites use qemu-user.
- Logs and generated music go to `$HEARTH_TEST_DIR` (default `$TMPDIR/hearth-tests`).

See [`tests/README.md`](../tests/README.md) for what each kind of suite covers.

## How features are made

Each larger feature starts as a plan in [`plan/`](../plan/): context, decisions, phases, and
tests. Each phase is built, tested with its own suites plus the full `tests/run.sh`, and
committed; the plan then gets "as built" notes. The plans are the best place to learn why
something works the way it does.

## Inside

[How Hearth works](architecture.md) explains the architecture (zones, the player, sync,
the endpoint protocol). The [HTTP API](api.md) lists the main routes.
