#!/bin/sh
# Hearth test runner: unit tests, then API and UI suites against real servers with silent
# outputs only (virtual outputs, fake MPD/Sonos/streaming services, generated tones).
# Real devices are never discovered: UPnP is limited to the fakes, MPD/mDNS and local sound
# cards are off.
#
#   tests/run.sh               all offline suites
#   tests/run.sh zones eq      selected suites
#   ONLINE=1 tests/run.sh      also suites that use MusicBrainz/Wikipedia (details)
#   tests/run.sh --list        print the suites that would run (after the filters below), one per line
#
# Filters and switches (CI uses them; see tests/README.md):
#   HEARTH_CI=1          leave out the "local" group (suites for this machine only: qemu, timing-sensitive)
#   HEARTH_SHARD=i/n     run only every n-th suite of the list, starting with the i-th (1-based)
#   HEARTH_DOCKER=0      leave out the suites that need Docker (also left out when Docker isn't there)
#   HEARTH_DOCKER=only   run only the suites that need Docker
#   HEARTH_SKIP_BUILD=1  use the binaries already in target/release (no cargo build)
#   HEARTH_SKIP_UNIT=1   don't run the unit tests
#   HEARTH_WINDOWS=1     Windows (Git Bash): hearth.exe, Windows paths in configs, `python` as
#                        python3, and only the Windows suite group (WINDOWS below)
#
# Needs: cargo, node (jsdom is installed into tests/ui on first run), python3, ffmpeg.
set -u
LIST_ONLY=""
[ "${1:-}" = "--list" ] && { LIST_ONLY=1; shift; }
ROOT=$(cd "$(dirname "$0")/.." && pwd)
# test servers, databases and fakes: on disk by default (/tmp is often a RAM disk that full runs can fill)
WORK=${HEARTH_TEST_DIR:-${XDG_CACHE_HOME:-$HOME/.cache}/hearth-tests/default}
BIN="$ROOT/target/release/hearth"
# the system's path list separator (HEARTH_MUSIC, HEARTH_BROWSE_ROOTS)
SEP=":"
if [ -n "${HEARTH_WINDOWS:-}" ]; then
    # native Windows programs read these paths from configs: C:/… instead of Git Bash's /c/…
    mkdir -p "$WORK"
    ROOT=$(cygpath -m "$ROOT"); WORK=$(cygpath -m "$WORK"); BIN="$ROOT/target/release/hearth.exe"; SEP=";"
    python3() { python "$@"; } # setup-python has python.exe; a python3 on the PATH may be the Store stub
    export PYTHONUTF8=1 PYTHONIOENCODING=utf-8 # the tests print "→" and "−"
fi
mkdir -p "$WORK/logs"
cd "$ROOT"
# Never the real desktop session: what media players play comes from a fake busctl, with no
# players unless a suite sets some (servers capturing system audio ask it, see hearth_core::mpris).
NO_MPRIS="$WORK/no-mpris.json"; echo '{"players": []}' > "$NO_MPRIS"
export HEARTH_BUSCTL="$ROOT/tests/fakes/fake_busctl.py" HEARTH_FAKE_MPRIS="$NO_MPRIS"
# Never this machine's CD drives (a disc in one would be ripped): suites that rip use a fake one.
export HEARTH_CD_DEVICES=""
# Never GitHub's releases: the update check is off, except in the suite that points it at a fake.
export HEARTH_UPDATE_CHECK=false

say() { printf '\033[1m%s\033[0m\n' "$*"; }
PASSED=""; FAILED=""

if [ -z "$LIST_ONLY" ]; then
    say "building"
    if [ -z "${HEARTH_SKIP_BUILD:-}" ]; then cargo build --release -q || exit 1; fi
    [ -x "$BIN" ] || { echo "no server binary at $BIN" >&2; exit 1; }
    sh tests/gen_music.sh "$WORK/music" || exit 1
    [ -d tests/ui/node_modules/jsdom ] || (cd tests/ui && npm install --silent --no-audit --no-fund) || exit 1
fi

PORT=9350
SERVER_PID=""
FAKE_PIDS=""
URL=""

# server LIBRARY [extra toml lines...]
# Is something (your own Hearth, another program) already listening on this port?
port_taken() { python3 -c "import socket,sys; s=socket.socket(); s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
try: s.bind(('127.0.0.1', $1))
except OSError: sys.exit(0)
sys.exit(1)"; }

server() {
    lib=$1; shift
    PORT=$((PORT + 1))
    while port_taken "$PORT"; do PORT=$((PORT + 1)); done
    URL="http://127.0.0.1:$PORT"
    cfg="$WORK/$SUITE.toml"
    printf '%s\n' "$@" > "$cfg"
    # Defaults (safe, silent) for every key the suite doesn't set itself.
    for kv in "listen = \"127.0.0.1:$PORT\"" "music_dirs = [\"$WORK/music/$lib\"]" "database = \"$WORK/$SUITE-$$.db\"" \
        "web_root = \"$ROOT/web\"" "themes_dir = \"$ROOT/themes\"" "local_outputs = false" "upnp = false" "mpd = false" "cast = false" \
        "capture = false" "inputs = false" "online_artwork = false" "online_info = false" "online_genres = false" "audio_analysis = false" "endpoint_port = 0" "snapcast_announce = false" "mdns_announce = false" "bridge_builds = \"$WORK/no-bridge-builds\"" "plugins_dir = \"$WORK/no-plugins\""; do
        grep -q "^${kv%% *} " "$cfg" || echo "$kv" >> "$cfg"
    done
    "$BIN" --config "$cfg" > "$WORK/logs/$SUITE-server.log" 2>&1 &
    SERVER_PID=$!
    # HEARTH_SLOW: emulated (qemu) builds start and answer more slowly
    for _ in $(seq 1 $((50 * ${HEARTH_SLOW:-1}))); do
        curl -sf "$URL/api/status" > /dev/null 2>&1 && break
        sleep 0.2
    done
    sleep 1 # let the first scan finish
}

# server_noconf DIR [VAR=value...]: a server with no config file at all, set up only by
# environment variables (release plan phase 2), started in DIR so it can't find a hearth.toml
# here. Silent like `server`: every device kind and online lookup is switched off by variables.
server_noconf() {
    dir=$1; shift
    PORT=$((PORT + 1))
    while port_taken "$PORT"; do PORT=$((PORT + 1)); done
    URL="http://127.0.0.1:$PORT"
    mkdir -p "$dir"
    (cd "$dir" && exec env HEARTH_LISTEN="\"127.0.0.1:$PORT\"" HEARTH_WEB_ROOT="$ROOT/web" HEARTH_THEMES_DIR="$ROOT/themes" \
        HEARTH_LOCAL_OUTPUTS=false HEARTH_UPNP=false HEARTH_MPD=false HEARTH_CAST=false HEARTH_CAPTURE=false HEARTH_INPUTS=false \
        HEARTH_ONLINE_ARTWORK=false HEARTH_ONLINE_INFO=false HEARTH_ONLINE_GENRES=false HEARTH_AUDIO_ANALYSIS=false \
        HEARTH_ENDPOINT_PORT=0 HEARTH_SNAPCAST_ANNOUNCE=false HEARTH_MDNS_ANNOUNCE=false HEARTH_ARTIST_NEWS=false \
        HEARTH_BRIDGE_BUILDS="$WORK/no-bridge-builds" HEARTH_PLUGINS_DIR="$WORK/no-plugins" "$@" "$BIN") > "$WORK/logs/$SUITE-server.log" 2>&1 &
    SERVER_PID=$!
    for _ in $(seq 1 50); do
        curl -sf "$URL/api/status" > /dev/null 2>&1 && break
        sleep 0.2
    done
    sleep 1
}

# fake COMMAND...: start a fake service and wait (up to 3 s) until it listens on a port, so the
# server never probes it before it's up (a cold Python start on a slow machine can take > 0.5 s)
fake() {
    "$@" > "$WORK/logs/$SUITE-fake-$(basename "$2" .py).log" 2>&1 & pid=$!; FAKE_PIDS="$FAKE_PIDS $pid"
    sleep 0.2
    for _ in $(seq 1 28); do
        ss -ltnupH 2> /dev/null | grep -q "pid=$pid," && break
        sleep 0.1
    done
    sleep 0.3
}

cleanup() {
    [ -n "$SERVER_PID" ] && kill "$SERVER_PID" 2> /dev/null
    for p in $FAKE_PIDS; do kill "$p" 2> /dev/null; done
    # wait until they have really gone (an emulated server takes a while to let go of its ports)
    for p in $SERVER_PID $FAKE_PIDS; do
        for _ in $(seq 1 50); do kill -0 "$p" 2> /dev/null || break; sleep 0.1; done
    done
    SERVER_PID=""; FAKE_PIDS=""
    sleep 0.3
}
trap cleanup EXIT INT TERM

# run TEST-COMMAND...: passes if the last line reports zero failures
run() {
    log="$WORK/logs/$SUITE.log"
    HEARTH_URL=$URL "$@" > "$log" 2>&1
    last=$(tail -1 "$log")
    case "$last" in
        *'"failures":0'* | *'"fail": 0'* | *'"fail":0'* | *'ALL PASSED'*) PASSED="$PASSED $SUITE"; printf '  ok    %-10s %s\n' "$SUITE" "$(grep -c '^PASS' "$log") checks" ;;
        *) FAILED="$FAILED $SUITE"; printf '  FAIL  %-10s see %s\n' "$SUITE" "$log"; grep -E '^FAIL|ERRORS|Error' "$log" | head -5 | sed 's/^/          /'
            # on GitHub Actions also as an annotation (readable without the logs)
            [ -n "${GITHUB_ACTIONS:-}" ] && echo "::error title=suite $SUITE failed::$( (grep -E '^FAIL|ERRORS|Error|Traceback' "$log" || tail -3 "$log") | head -5 | cut -c1-300 | tr '\n' '|')" ;;
    esac
}

MPD_FAKE="python3 tests/fakes/fake_mpd.py $WORK/mpd-fake.json 16600"
TONE="ffmpeg -loglevel quiet -re -f lavfi -i sine=frequency=1000:sample_rate=48000 -ac 2 -f s16le -"
SONOS_DEVICES='upnp_devices = ["http://127.0.0.1:18501/xml/device_description.xml", "http://127.0.0.1:18502/xml/device_description.xml", "http://127.0.0.1:18504/xml/device_description.xml"]'

suite_client()   { server basic "null_outputs = 3"; run node tests/ui/client.mjs web; }
suite_themes()   { server basic "null_outputs = 3"; run node tests/ui/themes.mjs web; }
suite_themeeditorgui() {
    d="$WORK/themes-editor-$$"; mkdir -p "$d"; cp -r "$ROOT/themes/." "$d/"
    server basic "null_outputs = 1" "themes_dir = \"$d\""; run node tests/ui/themeeditor.mjs web
}
suite_pagemotiongui() {
    d="$WORK/themes-motion-$$"; mkdir -p "$d"; cp -r "$ROOT/themes/." "$d/"
    server basic "null_outputs = 1" "themes_dir = \"$d\""; run node tests/ui/pagemotion.mjs web
}
# settings plan: Settings in groups, the search, a phone's list and back
suite_settingsnavgui() { server basic "null_outputs = 1"; run node tests/ui/settingsnav.mjs web; }
suite_layoutgui() { server basic "null_outputs = 1"; run node tests/ui/layoutgui.mjs web; }
suite_iconsgui() { server basic "null_outputs = 1"; run node tests/ui/icons.mjs web; }
suite_profilesgui() { server basic "null_outputs = 1"; run node tests/ui/profiles.mjs web; }
suite_cardsgui() { server basic "null_outputs = 1"; run node tests/ui/cards.mjs web; }
# Wave themes on a copy of the themes folder (the test adds and breaks files there).
suite_waves() {
    d="$WORK/themes-waves-$$"; mkdir -p "$d"; cp -r "$ROOT/themes/." "$d/"
    server basic "null_outputs = 1" "themes_dir = \"$d\""; run python3 tests/api/waves.py "$d"
}
suite_themeassets() { server basic "null_outputs = 1"; run python3 tests/api/themeassets.py; }
suite_zones()    { server long "null_outputs = 3"; run node tests/ui/zones.mjs web; }
suite_layout()   { server info "null_outputs = 1"; run node tests/ui/layout.mjs web; }
suite_range()    { fake $MPD_FAKE; server long "null_outputs = 1" 'mpd_hosts = ["127.0.0.1:16600"]'; run node tests/ui/range.mjs web; }
suite_mpd()      { fake $MPD_FAKE; server long "null_outputs = 1" 'mpd_hosts = ["127.0.0.1:16600"]'; run python3 tests/api/mpd.py "$WORK/mpd-fake.json" "$WORK"; }
suite_eqapi()    { fake $MPD_FAKE; HEARTH_CAPTURE_CMD=$TONE server long "null_outputs = 1" 'mpd_hosts = ["127.0.0.1:16600"]' "capture = true"; run node tests/api/eq.mjs "$WORK/mpd-fake.json"; }
suite_eq()       { fake $MPD_FAKE; HEARTH_CAPTURE_CMD=$TONE server long "null_outputs = 1" 'mpd_hosts = ["127.0.0.1:16600"]' "capture = true"; run node tests/ui/eq.mjs web; }
suite_capture()  {
    fake $MPD_FAKE
    HEARTH_CAPTURE_CMD="ffmpeg -loglevel quiet -re -f lavfi -i sine=frequency=440:sample_rate=48000 -ac 2 -f s16le -" \
        server long "null_outputs = 1" 'mpd_hosts = ["127.0.0.1:16600"]' "capture = true" "endpoint_port = 19351"
    HEARTH_EP_PORT=19351 run python3 tests/api/capture.py "$WORK/mpd-fake.json" "$ROOT" "$WORK/logs/capture-endpoint.log"
}
suite_services() {
    fake python3 tests/fakes/fake_sonos.py "$WORK/sonos-fake.json"
    fake python3 tests/fakes/fake_services.py "$WORK/music/radio.mp3" "$WORK/services-fake.json"
    HEARTH_TIDAL_AUTH=http://127.0.0.1:18600/tidal/token HEARTH_TIDAL_API=http://127.0.0.1:18600/tidal/v2 \
    HEARTH_SPOTIFY_ACCOUNTS=http://127.0.0.1:18600/spotify/accounts HEARTH_SPOTIFY_API=http://127.0.0.1:18600/spotify/v1 \
    HEARTH_RADIO_API=http://127.0.0.1:18600/radio HEARTH_PLAYS_SCALE=100 \
        server basic "null_outputs = 1" "upnp = true" 'upnp_allow = ["127.0.0.1"]' "$SONOS_DEVICES"
    sleep 4 # Sonos discovery
    run node tests/ui/services.mjs web
}
# Spotify Connect plan, phase 2: the account login (PKCE) against fake Spotify accounts and Web
# API servers; tokens refreshed and rotated; the catalog with the account's token.
suite_spotify() {
    fake python3 tests/fakes/fake_services.py "$WORK/music/radio.mp3" "$WORK/services-fake.json"
    HEARTH_SPOTIFY_ACCOUNTS=http://127.0.0.1:18600/spotify/accounts HEARTH_SPOTIFY_API=http://127.0.0.1:18600/spotify/v1 \
        server basic "null_outputs = 1"
    run python3 tests/api/spotify.py "$WORK/services-fake.json"
}
# Spotify Connect plan, phase 3: devices. A fake browser (instead of Chromium with the SDK) on
# the player page's socket, fake pactl and capture: sinks are files, nothing reaches the
# desktop's sound system; zones play on virtual outputs only.
spotify_server() {
    SINKS="$WORK/sinks-$$-$SUITE"; mkdir -p "$SINKS"
    BLOG="$WORK/fake-browser-$$-$SUITE.log"; PLOG="$WORK/pactl-$$-$SUITE.log"
    fake python3 tests/fakes/fake_services.py "$WORK/music/radio.mp3" "$WORK/services-fake.json"
    HEARTH_FAKE_SINKS="$SINKS" HEARTH_FAKE_BROWSER_LOG="$BLOG" \
    HEARTH_SPOTIFY_ACCOUNTS=http://127.0.0.1:18600/spotify/accounts HEARTH_SPOTIFY_API=http://127.0.0.1:18600/spotify/v1 \
        server basic "null_outputs = 2" \
        "spotify_browser = \"node $ROOT/tests/fakes/fake_browser.mjs {url}\"" \
        "spotify_capture = \"python3 $ROOT/tests/fakes/fake_parec.py $SINKS/{sink}\"" \
        "spotify_pactl = \"python3 $ROOT/tests/fakes/fake_pactl.py $PLOG\""
}
suite_spotifydevices() { spotify_server; run python3 tests/api/spotifydevices.py "$SINKS" "$BLOG" "$PLOG"; }
suite_spotifygui() { spotify_server; SINKS="$SINKS" BLOG="$BLOG" run node tests/ui/spotify.mjs web; }
# Spotify Connect plan, phases 4–5: the zone following a device, Hearth's controls, volume,
# playing from Hearth (fake browser playing like the SDK, fake Web API logging player requests).
# Spotify library plan, phase 1: the account's library mirrored (paging, sync, removal, logout)
suite_spotifylibrary() { spotify_server; run python3 tests/api/spotifylibrary.py "$WORK/services-fake.json"; }
# Spotify library plan, phases 2–5: Spotify tracks in Hearth's queue, played through a device
suite_spotifyqueue() { spotify_server; run python3 tests/api/spotifyqueue.py "$SINKS" "$BLOG" "$WORK/services-fake.json"; }
suite_spotifylibrarygui() { spotify_server; run node tests/ui/spotifylibrary.mjs web; }
suite_spotifyplay() { spotify_server; run python3 tests/api/spotifyplay.py "$SINKS" "$BLOG" "$WORK/services-fake.json"; }
suite_spotifyplaygui() { spotify_server; SINKS="$SINKS" BLOG="$BLOG" APILOG="$WORK/services-fake.json" run node tests/ui/spotifyplay.mjs web; }
suite_pair()     {
    fake python3 tests/fakes/fake_sonos.py "$WORK/sonos-fake.json"
    server basic "null_outputs = 1" "upnp = true" 'upnp_allow = ["127.0.0.1"]' "$SONOS_DEVICES"
    sleep 4
    run node tests/ui/pair.mjs web
}
suite_rangeapi() {
    fake $MPD_FAKE
    server long "null_outputs = 1" 'mpd_hosts = ["127.0.0.1:16600"]'
    HEARTH_URL=$URL python3 tests/api/range.py "$WORK/mpd-fake.json" 1 > "$WORK/logs/rangeapi-1.log" 2>&1
    # restart on the same database: the range must persist
    kill "$SERVER_PID"; sleep 1
    "$BIN" --config "$WORK/$SUITE.toml" > "$WORK/logs/$SUITE-server2.log" 2>&1 &
    SERVER_PID=$!
    sleep 2
    if grep -q '"fail": 0' "$WORK/logs/rangeapi-1.log"; then run python3 tests/api/range.py "$WORK/mpd-fake.json" 2
    else FAILED="$FAILED $SUITE"; echo "  FAIL  rangeapi   phase 1, see $WORK/logs/rangeapi-1.log"; fi
}
suite_details()  { server info "null_outputs = 1" "online_info = true"; run node tests/ui/details.mjs web; }
restart() { # $1: signal used to stop the server (INT = clean shutdown, KILL = crash)
    kill "-$1" "$SERVER_PID"; sleep 1.5
    "$BIN" --config "$WORK/$SUITE.toml" >> "$WORK/logs/$SUITE-server.log" 2>&1 &
    SERVER_PID=$!
    sleep 2
}
suite_persist()  {
    server long "null_outputs = 3"
    HEARTH_URL=$URL python3 tests/api/persist.py setup > "$WORK/logs/persist-setup.log" 2>&1
    restart TERM                  # clean shutdown (SIGTERM, as systemd sends) saves at once
    HEARTH_URL=$URL python3 tests/api/persist.py check > "$WORK/logs/persist-clean.log" 2>&1
    HEARTH_URL=$URL python3 tests/api/persist.py setup >> "$WORK/logs/persist-setup.log" 2>&1
    sleep 17                      # periodic save happens every 15 s
    restart KILL                  # crash: the periodic save must be enough
    if grep -q '"fail": 0' "$WORK/logs/persist-clean.log"; then run python3 tests/api/persist.py crash
    else FAILED="$FAILED $SUITE"; echo "  FAIL  persist    after clean restart, see $WORK/logs/persist-clean.log"; grep FAIL "$WORK/logs/persist-clean.log" | head -4; fi
}

suite_shutdown() { # SIGTERM while a network speaker streams and the app is open: Hearth still stops
    fake python3 tests/fakes/fake_renderer.py "$WORK/renderer-shutdown.json"
    server long 'upnp = true' 'upnp_allow = ["127.0.0.1"]' 'upnp_devices = ["http://127.0.0.1:18400/desc.xml"]'
    run python3 tests/api/shutdown.py "$SERVER_PID" "$WORK/logs/shutdown-server.log" "$WORK/renderer-shutdown.json"
}

suite_auth()     {
    server basic "null_outputs = 1" 'access_key = "test-key-123"' "endpoint_port = 19352"
    HEARTH_TEST_KEY=test-key-123 HEARTH_EP_PORT=19352 run python3 tests/api/auth.py "$ROOT"
}
suite_library()  {
    lib="libtest-$$"; d="$WORK/music/$lib"
    mkdir -p "$d/duets" "$d/sg"
    rg='-metadata REPLAYGAIN_TRACK_GAIN=-6.00dB -metadata REPLAYGAIN_TRACK_PEAK=0.5 -metadata REPLAYGAIN_ALBUM_GAIN=-8.00dB -metadata REPLAYGAIN_ALBUM_PEAK=0.5'
    ffmpeg -loglevel error -y -f lavfi -i sine=frequency=1000:duration=20 -ac 2 $rg -metadata title="Duet 1" -metadata artist="Alpha feat. Beta" \
        -metadata album_artist=Alpha -metadata album=Duets -metadata track=1 "$d/duets/01.flac"
    ffmpeg -loglevel error -y -f lavfi -i sine=frequency=500:duration=20 -ac 2 $rg -metadata title="Duet 2" -metadata artist="Alpha; Gamma" \
        -metadata album_artist=Alpha -metadata album=Duets -metadata track=2 "$d/duets/02.flac"
    ffmpeg -loglevel error -y -f lavfi -i sine=frequency=700:duration=5 -metadata title="Old Song" -metadata artist="Simon & Garfunkel" \
        -metadata album=Bridge "$d/sg/01.flac"
    fake $MPD_FAKE
    server "$lib" "null_outputs = 1" 'mpd_hosts = ["127.0.0.1:16600"]' "rescan_minutes = 0"
    run python3 tests/api/library.py "$d" "$WORK/mpd-fake.json"
}
suite_tags()     {
    lib="tagtest-$$"; d="$WORK/music/$lib"
    mkdir -p "$d/mixed" "$d/calm"
    t() { f=$1; shift; ffmpeg -loglevel error -y -f lavfi -i sine=frequency=600:duration=3 -metadata artist=Tagger "$@" "$d/$f"; }
    t mixed/01.flac -metadata title="Mixed 1" -metadata album=Mixed -metadata track=1 -metadata genre="Rock; Pop"
    t mixed/02.flac -metadata title="Mixed 2" -metadata album=Mixed -metadata track=2 -metadata genre=Jazz
    t calm/01.flac -metadata title="Calm 1" -metadata album=Calm -metadata track=1 -metadata genre=ambient
    t calm/02.flac -metadata title="Calm 2" -metadata album=Calm -metadata track=2 -metadata genre=Ambient
    mkdir -p "$d/quiet" "$d/obscure" "$d/unknown"
    t quiet/01.flac -metadata title="Quiet 1" -metadata album=Quiet -metadata track=1
    t quiet/02.flac -metadata title="Quiet 2" -metadata album=Quiet -metadata track=2
    t obscure/01.flac -metadata title="Obscure 1" -metadata album=Obscure -metadata track=1
    t unknown/01.flac -metadata title="Unknown 1" -metadata album=Unknown -metadata track=1
    : > "$WORK/mb-fake.log"
    fake python3 tests/fakes/fake_mb.py 18600 "$WORK/mb-fake.log"
    export HEARTH_MB_API=http://127.0.0.1:18600
    server "$lib" "null_outputs = 1" "rescan_minutes = 0" "online_genres = true"
    run python3 tests/api/tags.py "$d" "$WORK/mb-fake.log"
}
# playback fine-tuning plan: buffer per speaker (and Auto, phase 2), two null outputs and the
# fake network speaker
suite_buffering() {
    fake python3 tests/fakes/fake_renderer.py "$WORK/renderer-buf.json"
    # Auto's 30 stable minutes take 15 s here
    HEARTH_TEST_AUTO_SPEED=120 server long "null_outputs = 2" 'upnp = true' 'upnp_allow = ["127.0.0.1"]' 'upnp_devices = ["http://127.0.0.1:18400/desc.xml"]'
    HEARTH_TEST_AUTO=1 run python3 tests/api/buffering.py "$WORK/renderer-buf.json"
}
suite_netbuffer() {
    fake python3 tests/fakes/fake_renderer.py "$WORK/renderer.json"
    server long 'upnp = true' 'upnp_allow = ["127.0.0.1"]' 'upnp_devices = ["http://127.0.0.1:18400/desc.xml"]'
    run python3 tests/api/netbuffer.py "$WORK/renderer.json" "${NETBUFFER_SECS:-8}"
}
suite_signalpath() {
    fake python3 tests/fakes/fake_sonos.py "$WORK/sonos-fake.json"
    server basic "null_outputs = 2" "upnp = true" 'upnp_allow = ["127.0.0.1"]' "$SONOS_DEVICES" "music_dirs = [\"$WORK/music/basic\", \"$WORK/music/info\"]"
    sleep 4 # Sonos discovery
    run python3 tests/api/signalpath.py
}
suite_signalpathgui() { server basic "null_outputs = 2"; run node tests/ui/signalpath.mjs web; }
suite_health()   {
    fake python3 tests/fakes/fake_renderer.py "$WORK/renderer.json"
    server long "endpoint_port = 19351" 'upnp = true' 'upnp_allow = ["127.0.0.1"]' 'upnp_devices = ["http://127.0.0.1:18400/desc.xml"]'
    run python3 tests/api/health.py "$WORK/renderer.json"
}
suite_analysis() { server basic "null_outputs = 1" "audio_analysis = true" "music_dirs = [\"$WORK/music/basic\", \"$WORK/music/info\"]"; run python3 tests/api/analysis.py; }
# Automatic playlists plan, phase 1: sound features (tempo, key, energy, moods) on generated
# click tracks and chords (tests/gen/sound.py); the worker's idle wait shortened for the
# re-analysis check
suite_soundfeatures() {
    [ -d "$WORK/music/features" ] || python3 "$ROOT/tests/gen/sound.py" "$WORK/music/features"
    export HEARTH_ANALYSIS_IDLE_SECS=2
    server features "null_outputs = 1" "audio_analysis = true"
    unset HEARTH_ANALYSIS_IDLE_SECS
    run python3 tests/api/soundfeatures.py "$WORK/$SUITE-$$.db"
}
suite_analysisgui() { server basic "null_outputs = 1" "audio_analysis = true"; run node tests/ui/analysis.mjs web; }
suite_query()    { server basic "null_outputs = 1" "music_dirs = [\"$WORK/music/basic\", \"$WORK/music/info\"]"; run python3 tests/api/query.py; }
suite_searchgui() { server basic "null_outputs = 1" "music_dirs = [\"$WORK/music/basic\", \"$WORK/music/info\"]"; run node tests/ui/search.mjs web; }
suite_pluginsearchgui() { server basic "null_outputs = 1"; run node tests/ui/pluginsearch.mjs web; }
suite_tagsgui()  { server basic "null_outputs = 1"; run node tests/ui/tags.mjs web; }
suite_librarygui() { server basic "null_outputs = 1"; run node tests/ui/library.mjs web; }
suite_timers()   { fake $MPD_FAKE; server basic "null_outputs = 1" 'mpd_hosts = ["127.0.0.1:16600"]' "music_dirs = [\"$WORK/music/basic\", \"$WORK/music/long\"]"; run python3 tests/api/timers.py "$WORK/mpd-fake.json"; }
suite_timersgui() { server basic "null_outputs = 2"; run node tests/ui/timers.mjs web; }
suite_calibrate() { fake $MPD_FAKE; server long "null_outputs = 1" 'mpd_hosts = ["127.0.0.1:16600"]'; run python3 tests/api/calibrate.py "$WORK/mpd-fake.json"; }
suite_cast()     {
    [ -f "$WORK/cast.pem" ] || openssl req -x509 -newkey rsa:2048 -nodes -days 3650 -subj /CN=fake-cast \
        -keyout "$WORK/cast.key" -out "$WORK/cast.pem" 2> /dev/null
    export CERT="$WORK/cast.pem" KEY="$WORK/cast.key"
    fake python3 tests/fakes/fake_cast.py
    server basic 'cast_devices = ["127.0.0.1:18009"]'; run python3 tests/api/cast.py
}
suite_webendpoint() { server basic 'access_key = "test-key-123"'; HEARTH_TEST_KEY=test-key-123 run node tests/api/webendpoint.mjs; }
# Browser extension plan: the extension's own protocol code links, sends a resampled tone to a fake
# MPD speaker and reports what plays (no browser needed; browser/test has the unit tests, and
# extensiongui drives the real extension in Chromium)
suite_browserext() { fake $MPD_FAKE; server long "null_outputs = 1" 'mpd_hosts = ["127.0.0.1:16600"]'; run sh -c 'node --test browser/test/*.test.js && node tests/api/browserext.mjs "$1"' _ "$WORK/mpd-fake.json"; }
suite_extensiongui() { fake $MPD_FAKE; server long "null_outputs = 1" 'mpd_hosts = ["127.0.0.1:16600"]'; run node tests/ui/extension.mjs "$WORK/mpd-fake.json" "$WORK/logs/$SUITE-server.log"; }
suite_extensionfirefoxgui() { fake $MPD_FAKE; server long "null_outputs = 1" 'mpd_hosts = ["127.0.0.1:16600"]'; run node tests/ui/extension-firefox.mjs "$WORK/mpd-fake.json"; }
suite_webplayer() { server basic "null_outputs = 1"; run node tests/ui/webplayer.mjs; }
suite_thisbrowsergui() { server basic "null_outputs = 1" 'https_listen = "127.0.0.1:19445"'; run node tests/ui/thisbrowser.mjs web; }
suite_https()    {
    d="$WORK/https-$$"; mkdir -p "$d"
    server basic "null_outputs = 1" 'https_listen = "127.0.0.1:19443"' "database = \"$d/hearth.db\""
    run python3 tests/api/https.py selfsigned 19443 "$d/tls"
}
suite_httpsbad() {
    server basic "null_outputs = 1" 'https_listen = "127.0.0.1:19444"' 'tls_cert = "/nonexistent/cert.pem"' 'tls_key = "/nonexistent/key.pem"'
    run python3 tests/api/https.py bad 19444
}
suite_flac()     { server basic "endpoint_port = 19351"; run python3 tests/api/flac.py "$WORK/logs/flac-ep.log"; }
# Audio inputs and sound cards from a fake device list (virtual devices only, never real ones).
suite_inputs()   {
    dev="$WORK/devices-$$.json"
    printf '%s' '{"outputs":[{"id":"virtual-1","name":"Fake DAC"}],"inputs":[{"id":"virtual-in-1","name":"Fake line in","rate":96000,"channels":2,"bits":24},{"id":"virtual-in-2","name":"Fake mic","rate":48000,"channels":1,"bits":16,"drift_ppm":500}]}' > "$dev"
    HEARTH_FAKE_DEVICES="$dev" server basic "local_outputs = true" "inputs = true" "endpoint_port = 19353"
    HEARTH_EP_PORT=19353 run python3 tests/api/inputs.py "$dev"
}
suite_inputsgui() {
    dev="$WORK/devices-gui-$$.json"
    printf '%s' '{"outputs":[{"id":"virtual-1","name":"Fake DAC"}],"inputs":[{"id":"virtual-in-1","name":"Fake line in","rate":96000,"channels":2,"bits":24},{"id":"virtual-in-2","name":"Fake mic","rate":48000,"channels":1,"bits":16}]}' > "$dev"
    HEARTH_FAKE_DEVICES="$dev" server basic "local_outputs = true" "inputs = true" "null_outputs = 1"
    run node tests/ui/inputs.mjs web
}
suite_bridge()   { server basic "null_outputs = 1" "endpoint_port = 19354" 'access_key = "test-key-123"'; HEARTH_TEST_KEY=test-key-123 HEARTH_EP_PORT=19354 run python3 tests/api/bridge.py; }
# The real hearth-bridge with virtual devices only (HEARTH_FAKE_DEVICES is set by the test).
suite_bridgeprog() { server basic "null_outputs = 1" "endpoint_port = 19355"; HEARTH_EP_PORT=19355 run python3 tests/api/bridgeprog.py "$WORK"; }
# The Raspberry Pi builds (tools/build_arm64.sh) under qemu-user: the bridge program suite with
# the arm64 bridge, and an API suite against the arm64 server.
ARM64="$ROOT/target/arm64"
suite_bridgearm64() { export HEARTH_SLOW=4;
    server basic "null_outputs = 1" "endpoint_port = 19363"
    HEARTH_BRIDGE_BIN="$ARM64/qemu/hearth-bridge" HEARTH_EP_PORT=19363 run python3 tests/api/bridgeprog.py "$WORK"
    unset HEARTH_SLOW
}
suite_bridgeupdatearm64() { export HEARTH_SLOW=4; b="$WORK/bridge-builds-arm-$$"; server basic "null_outputs = 1" "endpoint_port = 19368" "bridge_builds = \"$b\""; HEARTH_EP_PORT=19368 HEARTH_BUILDS="$b" HEARTH_BRIDGE_BIN="$ARM64/qemu/hearth-bridge" run python3 tests/api/bridgeupdate.py "$WORK"; unset HEARTH_SLOW; }
suite_controlsarm64() { export HEARTH_SLOW=4; server basic "null_outputs = 1" "endpoint_port = 19370"; HEARTH_EP_PORT=19370 HEARTH_BRIDGE_BIN="$ARM64/qemu/hearth-bridge" run python3 tests/api/controls.py "$WORK"; unset HEARTH_SLOW; }
suite_kioskarm64() { export HEARTH_SLOW=4; server basic "null_outputs = 1" "endpoint_port = 19365" 'access_key = "kiosk-key-1"'; HEARTH_KEY=kiosk-key-1 HEARTH_EP_PORT=19365 HEARTH_BRIDGE_BIN="$ARM64/qemu/hearth-bridge" run python3 tests/api/kiosk.py "$WORK"; unset HEARTH_SLOW; }
suite_serverarm64() { export HEARTH_SLOW=4;
    BIN_NATIVE=$BIN; BIN="$ARM64/qemu/hearth"
    server basic "null_outputs = 1" "music_dirs = [\"$WORK/music/basic\", \"$WORK/music/info\"]"
    run python3 tests/api/query.py
    BIN=$BIN_NATIVE
    unset HEARTH_SLOW
}
# Card mixers (fake ones in files) for Hearth's volume: the server's own card and a bridge's.
# Exclusive mode (Windows plan, phase 3) on fake cards with an exclusive mode, here and on a bridge.
suite_exclusive() {
    dev="$WORK/exclusive-devices-$$.json"
    printf '%s' '{"outputs":[{"id":"virtual-1","name":"Exclusive DAC","exclusive":true},{"id":"virtual-2","name":"Plain DAC"}]}' > "$dev"
    HEARTH_FAKE_DEVICES="$dev" server basic "local_outputs = true" "endpoint_port = 19357"
    HEARTH_EP_PORT=19357 run python3 tests/api/exclusive.py "$WORK"
}
suite_volume()   {
    dev="$WORK/volume-devices-$$.json" mix="$WORK/volume-mixer-$$.json"
    printf '%s' '{"volume": 40, "muted": false}' > "$mix"
    printf '%s' "{\"outputs\":[{\"id\":\"virtual-1\",\"name\":\"Fake DAC\",\"mixer\":\"$mix\"},{\"id\":\"virtual-2\",\"name\":\"Plain DAC\"}]}" > "$dev"
    HEARTH_FAKE_DEVICES="$dev" server basic "local_outputs = true" "endpoint_port = 19356"
    HEARTH_EP_PORT=19356 run python3 tests/api/volume.py "$WORK" "$mix"
}
# Settings → Devices with this server (fake card with a fake mixer) and a fake bridge.
suite_bridgesgui() {
    dev="$WORK/bgui-devices-$$.json" mix="$WORK/bgui-mixer-$$.json"
    printf '%s' '{"volume": 50}' > "$mix"
    printf '%s' "{\"outputs\":[{\"id\":\"virtual-1\",\"name\":\"Fake DAC\",\"mixer\":\"$mix\"},{\"id\":\"virtual-2\",\"name\":\"Plain DAC\"}]}" > "$dev"
    b="$WORK/bgui-builds-$$"; mkdir -p "$b"; printf 'build\n' > "$b/hearth-bridge-testarch"; printf '9.9.9-ui\n' > "$b/hearth-bridge-testarch.version"
    HEARTH_FAKE_DEVICES="$dev" server basic "local_outputs = true" "null_outputs = 1" "endpoint_port = 19357" "bridge_builds = \"$b\""
    HEARTH_EP_PORT=19357 run node tests/ui/bridges.mjs web
}
# Every per-output/per-input feature on a real bridge card and input (virtual devices only).
suite_snapcast() { server basic "null_outputs = 1" "endpoint_port = 19360" "snapcast = true" "snapcast_port = 11704"; HEARTH_EP_PORT=19360 HEARTH_SNAP_PORT=11704 run python3 tests/api/snapcast.py; }
suite_snapcastgui() { server basic "null_outputs = 1" "endpoint_port = 19361" "snapcast = true" "snapcast_port = 11705"; HEARTH_EP_PORT=19361 HEARTH_SNAP_PORT=11705 run node tests/ui/snapcast.mjs web; }
suite_groupsync() {
    FAKE_MPD_DELAY_MS=700 FAKE_MPD_PPM=300 fake $MPD_FAKE
    FAKE_SONOS_DELAY_MS=2300 FAKE_SONOS_PPM=-200 fake python3 tests/fakes/fake_sonos.py "$WORK/sonos-fake.json"
    server long "null_outputs = 1" 'mpd_hosts = ["127.0.0.1:16600"]' "upnp = true" 'upnp_allow = ["127.0.0.1"]' "$SONOS_DEVICES" "endpoint_port = 19362"
    HEARTH_EP_PORT=19362 run python3 tests/api/groupsync.py "$WORK/mpd-fake.json" "$WORK/sonos-fake.json"
}
suite_groupsyncgui() { FAKE_MPD_DELAY_MS=700 FAKE_MPD_PPM=300 fake $MPD_FAKE; server long "null_outputs = 1" 'mpd_hosts = ["127.0.0.1:16600"]'; run node tests/ui/groupsync.mjs web; }
suite_kiosk()    { server basic "null_outputs = 1" "endpoint_port = 19364" 'access_key = "kiosk-key-1"'; HEARTH_KEY=kiosk-key-1 HEARTH_EP_PORT=19364 run python3 tests/api/kiosk.py "$WORK"; }
suite_screen()   { server basic "null_outputs = 1" "endpoint_port = 19366"; HEARTH_EP_PORT=19366 run python3 tests/api/screen.py "$WORK"; }
suite_bridgeupdate() { b="$WORK/bridge-builds-$$"; server basic "null_outputs = 1" "endpoint_port = 19367" "bridge_builds = \"$b\""; HEARTH_EP_PORT=19367 HEARTH_BUILDS="$b" run python3 tests/api/bridgeupdate.py "$WORK"; }
suite_controls() { server basic "null_outputs = 1" "endpoint_port = 19369"; HEARTH_EP_PORT=19369 run python3 tests/api/controls.py "$WORK"; }
# the server role: its own server and bridge (not the shared test server)
suite_serverpi() { run python3 tests/api/serverpi.py "$WORK"; }
suite_albumheadgui() { server basic "null_outputs = 1"; run node tests/ui/albumhead.mjs web; }
# Real layout in a headless Chromium (Docker image hearth-shot, built on first use).
suite_layoutshots() {
    docker image inspect hearth-shot > /dev/null 2>&1 || docker build -q -t hearth-shot tools/ui-shot > /dev/null
    : > "$WORK/covers-fake.log"
    fake python3 tests/fakes/fake_covers.py 18610 "$WORK/covers-fake.log"
    cd="$WORK/cd-$SUITE-$$"; status="$WORK/cd-status-$SUITE-$$"; mkdir -p "$cd/fakesr0" "$status"
    python3 - "$cd/fakesr0" << 'PY'
import struct, sys
d = sys.argv[1]
pcm = bytes(30 * 75 * 2352)
open(f"{d}/01.wav", "wb").write(b"RIFF" + struct.pack("<I", 36 + len(pcm)) + b"WAVEfmt " + struct.pack("<IHHIIHH", 16, 1, 2, 44100, 176400, 4, 16) + b"data" + struct.pack("<I", len(pcm)) + pcm)
open(f"{d}/02.wav", "wb").write(open(f"{d}/01.wav", "rb").read())
open(f"{d}/cdinfo.txt", "w").write("CD-ROM Track List (1 - 2)\n  1: 00:02:00  000000 audio  false  no    2        no\n  2: 00:32:00  002250 audio  false  no    2        no\n170: 01:02:00  004500 leadout\nCD-TEXT for Disc:\n\tTITLE: A rather long album title on the disc in the drive\n\tPERFORMER: Someone\n")
open(f"{d}/speed", "w").write("1")
PY
    export $(cover_env) HEARTH_TEST_DRAFTS=1 HEARTH_CD_DEVICES=/dev/fakesr0 HEARTH_CD_STATUS_DIR="$status" HEARTH_FAKE_CD_DIR="$cd"
    HEARTH_CDINFO="python3 $ROOT/tests/fakes/fake_cdinfo.py" HEARTH_CDPARANOIA="python3 $ROOT/tests/fakes/fake_cdparanoia.py" HEARTH_EJECT="python3 $ROOT/tests/fakes/fake_eject.py" \
        server basic "null_outputs = 2" "endpoint_port = 19377" "staging_dir = \"$WORK/staging-$SUITE-$$\""
    for v in $(cover_env) HEARTH_TEST_DRAFTS=1 HEARTH_CD_STATUS_DIR=x HEARTH_FAKE_CD_DIR=x; do unset "${v%%=*}"; done
    export HEARTH_CD_DEVICES=""
    HEARTH_EP_PORT=19377 RIP_STATUS="$status" REPORTS_DB="$WORK/$SUITE-$$.db" run node tests/ui/shots.mjs "$WORK/logs"
}
# finalization plan, phase 3: the web app end to end in a real headless Chromium (the
# layoutshots browser): every page and Settings tab as open/admin/user/listener/guest, with the
# Milkdrop plugin on; radio from the fake directory
e2e_browser() { docker image inspect hearth-shot > /dev/null 2>&1 || docker build -q -t hearth-shot tools/ui-shot > /dev/null; }
suite_e2ecrawl() {
    e2e_browser
    d="$WORK/plugins-e2e-$$"; mkdir -p "$d"; cp -r "$ROOT/plugins/milkdrop" "$d/"
    fake python3 tests/fakes/fake_services.py "$WORK/music/radio.mp3" "$WORK/services-fake.json"
    HEARTH_RADIO_API=http://127.0.0.1:18600/radio server basic "null_outputs = 2" "plugins_dir = \"$d\""
    run node tests/e2e/crawl.mjs "$WORK/logs"
}
# the main flows with real clicks, from the first-run wizard of a server without a config file
suite_e2eflow() {
    e2e_browser
    d="$WORK/noconf-e2e-$$"; mkdir -p "$d/run" "$d/plugins"; cp -r "$ROOT/plugins/milkdrop" "$d/plugins/"
    server_noconf "$d/run" HEARTH_DATA="$d/data" HEARTH_NULL_OUTPUTS=2 HEARTH_BROWSE_ROOTS="$WORK/music" HEARTH_PLUGINS_DIR="$d/plugins"
    run node tests/e2e/flow.mjs "$WORK/music" "$WORK/logs"
}
suite_inputsviewgui() { server basic "null_outputs = 1"; run node tests/ui/inputsview.mjs web; }
suite_npcolorsgui() { server basic "null_outputs = 1"; run node tests/ui/npcolors.mjs web; }
suite_vugui()    { server basic "null_outputs = 1"; run node tests/ui/vu.mjs web; }
suite_pluginpointsgui() { server basic "null_outputs = 1"; run node tests/ui/pluginpoints.mjs web; }
# the example plugin in a plugins folder of its own, per suite
plugins_dir() { d="$WORK/plugins-$1-$$"; mkdir -p "$d"; cp -r "$ROOT/examples/plugins/links" "$d/"; echo "$d"; }
suite_plugins() { d=$(plugins_dir api); server basic "null_outputs = 1" "plugins_dir = \"$d\""; run python3 tests/api/plugins.py "$ROOT" "$d"; }
suite_pluginsgui() { d=$(plugins_dir gui); server basic "null_outputs = 1" "plugins_dir = \"$d\""; run node tests/ui/plugins.mjs web; }
suite_pluginsafegui() { d=$(plugins_dir safe); server basic "null_outputs = 1" "plugins_dir = \"$d\""; run node tests/ui/plugins.mjs web safe; }
# the Milkdrop plugin that comes with Hearth (plugins/milkdrop), in a plugins folder of its own
suite_milkdropgui() { d="$WORK/plugins-md-$$"; mkdir -p "$d"; cp -r "$ROOT/plugins/milkdrop" "$d/"; server basic "null_outputs = 1" "plugins_dir = \"$d\""; run node tests/ui/milkdrop.mjs web "$ROOT"; }
# Settings → Plugins with the plugins that come with Hearth (Milkdrop, the knob) switched on: the
# other settings tabs stay reachable
# Release plan phase 2: a server with no config file (only HEARTH_* variables), the setup API,
# music folders added at run time, the folder browser; and the setup wizard in the web app
suite_setup() {
    d="$WORK/noconf-$$"; mkdir -p "$d/browse/a/b" "$d/browse/.hidden" "$d/run"
    server_noconf "$d/run" HEARTH_DATA="$d/data" HEARTH_NULL_OUTPUTS=1 HEARTH_BROWSE_ROOTS="$d/browse$SEP$WORK/music"
    run python3 tests/api/setup.py "$d" "$WORK/music/basic" "$WORK/logs/$SUITE-server.log" "$PORT"
}
# Release plan, phase 7: the update notice and bridge builds from releases, against a fake
# release API; the suite starts its own servers (off in the config, a release, a pre-release).
suite_updates() {
    fp=18660; while port_taken "$fp"; do fp=$((fp + 1)); done
    fake python3 tests/fakes/fake_releases.py "$fp"
    run python3 tests/api/updates.py "$BIN" "$WORK" "$fp"
}
suite_setupgui() {
    d="$WORK/noconf-gui-$$"; mkdir -p "$d/run"
    server_noconf "$d/run" HEARTH_DATA="$d/data" HEARTH_NULL_OUTPUTS=1 HEARTH_BROWSE_ROOTS="$WORK/music"
    run node tests/ui/setup.mjs web "$WORK/music"
}
suite_pluginstabsgui() { d="$WORK/plugins-tabs-$$"; mkdir -p "$d"; cp -r "$ROOT/plugins/milkdrop" "$ROOT/plugins/knob" "$d/"; server basic "null_outputs = 1" "plugins_dir = \"$d\""; run node tests/ui/pluginstabs.mjs web; }
# Plugins plan, phase 7: Hearth's own optional features as built-in plugins, switched off and on
suite_builtins() { server basic "null_outputs = 1"; run python3 tests/api/builtins.py; }
suite_builtinsgui() { server basic "null_outputs = 1"; run node tests/ui/builtins.mjs web; }
# Plugins plan, phase 4: plugin backends (WASM): the test plugin and the ListenBrainz example,
# built for wasm32 in Docker (tools/build_wasm_plugins.sh), ListenBrainz played by a fake server
suite_wasmplugins() {
    if ! "$ROOT/tools/build_wasm_plugins.sh" > "$WORK/logs/wasmplugins-build.log" 2>&1; then
        FAILED="$FAILED $SUITE"; printf '  FAIL  %-10s building the plugins failed, see %s\n' "$SUITE" "$WORK/logs/wasmplugins-build.log"; return
    fi
    d="$WORK/plugins-wasm-$$"; mkdir -p "$d"
    for p in tests/plugins/wasmtest examples/plugins/listenbrainz; do
        n=$(basename "$p"); mkdir -p "$d/$n"; cp "$ROOT/$p/plugin.toml" "$ROOT/$p/plugin.wasm" "$d/$n/"
        [ -d "$ROOT/$p/web" ] && cp -r "$ROOT/$p/web" "$d/$n/"
    done
    sed -i 's/^hosts = \["api.listenbrainz.org"\]/hosts = ["api.listenbrainz.org", "127.0.0.1"]/' "$d/listenbrainz/plugin.toml"
    fake python3 tests/fakes/fake_http.py 18700 "$WORK/http-fake.json"
    export HEARTH_PLAYS_SCALE=10; server basic "null_outputs = 1" "plugins_dir = \"$d\""; unset HEARTH_PLAYS_SCALE
    run python3 tests/api/wasmplugins.py "$WORK/http-fake.json"
}
suite_wasmhooks() {
    if ! "$ROOT/tools/build_wasm_plugins.sh" tests/plugins/hooktest examples/plugins/ratings > "$WORK/logs/wasmhooks-build.log" 2>&1; then
        FAILED="$FAILED $SUITE"; printf '  FAIL  %-10s building the plugins failed, see %s\n' "$SUITE" "$WORK/logs/wasmhooks-build.log"; return
    fi
    d="$WORK/plugins-hooks-$$"; mkdir -p "$d"
    for p in tests/plugins/hooktest examples/plugins/ratings; do
        n=$(basename "$p"); mkdir -p "$d/$n"; cp "$ROOT/$p/plugin.toml" "$ROOT/$p/plugin.wasm" "$d/$n/"
        for sub in web migrations; do [ -d "$ROOT/$p/$sub" ] && cp -r "$ROOT/$p/$sub" "$d/$n/"; done
    done
    # its own copy of the library: the test changes a file and imports an album into it
    lib="hooks-$$"; cp -r "$WORK/music/basic" "$WORK/music/$lib"; staging="$WORK/staging-$SUITE-$$"
    # a database folder of its own: plugin-data/ lands next to the database (fresh every run)
    data="$WORK/hooks-data-$$"; mkdir -p "$data"
    export HEARTH_TEST_DRAFTS=1 HEARTH_PLAYS_SCALE=10
    server "$lib" "null_outputs = 1" "rescan_minutes = 0" "plugins_dir = \"$d\"" "staging_dir = \"$staging\"" "database = \"$data/hearth.db\""
    unset HEARTH_TEST_DRAFTS HEARTH_PLAYS_SCALE
    run python3 tests/api/wasmhooks.py "$WORK/music/$lib" "$data"
}
suite_mcp() {
    # with the Mixes plugin next to it (off at first), for start_radio
    if ! "$ROOT/tools/build_wasm_plugins.sh" plugins/mcp plugins/mixes > "$WORK/logs/mcp-build.log" 2>&1; then
        FAILED="$FAILED $SUITE"; printf '  FAIL  %-10s building the plugins failed, see %s\n' "$SUITE" "$WORK/logs/mcp-build.log"; return
    fi
    d="$WORK/plugins-mcp-$$"; mkdir -p "$d/mcp" "$d/mixes"; cp -r "$ROOT/plugins/mcp/plugin.toml" "$ROOT/plugins/mcp/plugin.wasm" "$ROOT/plugins/mcp/web" "$d/mcp/"
    cp -r "$ROOT/plugins/mixes/plugin.toml" "$ROOT/plugins/mixes/plugin.wasm" "$ROOT/plugins/mixes/web" "$ROOT/plugins/mixes/migrations" "$d/mixes/"
    lib="mcp-$$"; cp -r "$WORK/music/basic" "$WORK/music/$lib"; data="$WORK/mcp-data-$$"; mkdir -p "$data"
    server "$lib" "null_outputs = 1" "rescan_minutes = 0" "plugins_dir = \"$d\"" "database = \"$data/hearth.db\""
    run python3 tests/api/mcp.py "$BIN"
}
suite_suggestions() {
    lib="sug-$$"; cp -r "$WORK/music/basic" "$WORK/music/$lib"
    server "$lib" "null_outputs = 1" "rescan_minutes = 0"
    run python3 tests/api/suggestions.py
}
suite_vujs()     { run node tests/ui/vujs.mjs; }
suite_zonectlgui() { server basic "null_outputs = 3"; run node tests/ui/zonectl.mjs web; }
suite_metaedit() {
    lib="metaedit-$$"; cp -r "$WORK/music/basic" "$WORK/music/$lib"
    server "$lib" "null_outputs = 1" "rescan_minutes = 0"
    run python3 tests/api/metaedit.py "$WORK/music/$lib"
}
suite_metaeditgui() {
    lib="metaeditgui-$$"; cp -r "$WORK/music/basic" "$WORK/music/$lib"
    server "$lib" "null_outputs = 1" "rescan_minutes = 0"
    run node tests/ui/metaedit.mjs web
}
suite_metamulti() {
    : > "$WORK/covers-fake.log"
    fake python3 tests/fakes/fake_covers.py 18610 "$WORK/covers-fake.log"
    lib="metamulti-$$"; cp -r "$WORK/music/basic" "$WORK/music/$lib"
    export $(cover_env); server "$lib" "null_outputs = 1" "rescan_minutes = 0"
    for v in $(cover_env); do unset "${v%%=*}"; done
    run python3 tests/api/metamulti.py "$WORK/covers-fake.log"
}
suite_metamultigui() {
    : > "$WORK/covers-fake.log"
    fake python3 tests/fakes/fake_covers.py 18610 "$WORK/covers-fake.log"
    lib="metamultigui-$$"; cp -r "$WORK/music/basic" "$WORK/music/$lib"
    export $(cover_env); server "$lib" "null_outputs = 1" "rescan_minutes = 0"
    for v in $(cover_env); do unset "${v%%=*}"; done
    run node tests/ui/metamulti.mjs web
}
suite_writeback() {
    lib="writeback-$$"; d="$WORK/music/$lib"; cp -r "$WORK/music/basic" "$d"; mkdir -p "$d/formats"
    ffmpeg -loglevel error -y -f lavfi -i sine=frequency=500:duration=3 -c:a aac -metadata title="AAC 1" -metadata artist="Format Artist" -metadata album=Formats -metadata track=1 "$d/formats/01.m4a"
    ffmpeg -loglevel error -y -f lavfi -i sine=frequency=600:duration=3 -c:a libvorbis -metadata title="Vorbis 2" -metadata artist="Format Artist" -metadata album=Formats -metadata track=2 "$d/formats/02.ogg"
    server "$lib" "null_outputs = 1" "rescan_minutes = 0"
    run python3 tests/api/writeback.py "$d"
}
suite_writebackgui() {
    lib="writebackgui-$$"; d="$WORK/music/$lib"; cp -r "$WORK/music/basic" "$d"
    server "$lib" "null_outputs = 1" "rescan_minutes = 0"
    export WB_MUSIC="$d"; run node tests/ui/writeback.mjs web
}
suite_drafts() {
    : > "$WORK/covers-fake.log"
    fake python3 tests/fakes/fake_covers.py 18610 "$WORK/covers-fake.log"
    lib="drafts-$$"; mkdir -p "$WORK/music/$lib"; staging="$WORK/staging-$SUITE-$$"
    export $(cover_env) HEARTH_TEST_DRAFTS=1; server "$lib" "null_outputs = 1" "rescan_minutes = 0" "staging_dir = \"$staging\""
    for v in $(cover_env) HEARTH_TEST_DRAFTS=1; do unset "${v%%=*}"; done
    run python3 tests/api/drafts.py "$WORK/music/$lib" "$staging"
}
suite_draftsgui() {
    : > "$WORK/covers-fake.log"
    fake python3 tests/fakes/fake_covers.py 18610 "$WORK/covers-fake.log"
    lib="draftsgui-$$"; mkdir -p "$WORK/music/$lib"
    export $(cover_env) HEARTH_TEST_DRAFTS=1; server "$lib" "null_outputs = 1" "rescan_minutes = 0" "staging_dir = \"$WORK/staging-$SUITE-$$\""
    for v in $(cover_env) HEARTH_TEST_DRAFTS=1; do unset "${v%%=*}"; done
    DRAFTS_MUSIC="$WORK/music/$lib" run node tests/ui/drafts.mjs web
}
suite_recording() {
    : > "$WORK/covers-fake.log"; : > "$WORK/fpcalc.log"
    fake python3 tests/fakes/fake_covers.py 18610 "$WORK/covers-fake.log"
    src="$WORK/rec-src-$$.wav"; mpris="$WORK/rec-mpris-$$.json"; staging="$WORK/staging-$SUITE-$$"
    echo '{"players": []}' > "$mpris"
    python3 -c "import wave; w = wave.open('$src', 'wb'); w.setnchannels(2); w.setsampwidth(2); w.setframerate(48000); w.writeframes(bytes(19200)); w.close()"
    export $(cover_env) HEARTH_ACOUSTID_API=http://127.0.0.1:18610/acoustid HEARTH_FPCALC="$ROOT/tests/fakes/fake_fpcalc.py" HEARTH_FAKE_FPCALC_LOG="$WORK/fpcalc.log"
    HEARTH_TEST_FULL_DISK="$staging.full" HEARTH_FAKE_MPRIS="$mpris" HEARTH_CAPTURE_CMD="ffmpeg -loglevel quiet -re -readrate_initial_burst 0 -i $src -f s16le -ac 2 -ar 48000 -" server basic "null_outputs = 1" "capture = true" "staging_dir = \"$staging\""
    for v in $(cover_env) HEARTH_ACOUSTID_API=x HEARTH_FPCALC=x HEARTH_FAKE_FPCALC_LOG=x; do unset "${v%%=*}"; done
    run python3 tests/api/recording.py "$src" "$mpris" "$staging"
}
suite_recordinggui() {
    src="$WORK/recgui-src-$$.wav"; staging="$WORK/staging-$SUITE-$$"
    python3 - "$src" << 'PY'
import math, struct, sys, wave
w = wave.open(sys.argv[1], "wb"); w.setnchannels(2); w.setsampwidth(2); w.setframerate(48000)
for f, secs in [(0, 0.3), (440, 1.5), (0, 1), (660, 1.5), (0, 60)]:
    w.writeframes(b"".join(struct.pack("<hh", v, v) for v in (int(math.sin(2 * math.pi * f * i / 48000) * 9000) if f else 0 for i in range(int(secs * 48000)))))
w.close()
PY
    HEARTH_CAPTURE_CMD="ffmpeg -loglevel quiet -re -readrate_initial_burst 0 -i $src -f s16le -ac 2 -ar 48000 -" server basic "null_outputs = 1" "capture = true" "staging_dir = \"$staging\""
    run node tests/ui/recording.mjs web
}
suite_draftedit() {
    staging="$WORK/staging-$SUITE-$$"
    HEARTH_TEST_DRAFTS=1 server basic "null_outputs = 1" "staging_dir = \"$staging\""
    run python3 tests/api/draftedit.py "$staging"
}
suite_drafteditgui() {
    HEARTH_TEST_DRAFTS=1 server basic "null_outputs = 1" "staging_dir = \"$WORK/staging-$SUITE-$$\""
    run node tests/ui/draftedit.mjs web
}
suite_ripping() {
    : > "$WORK/covers-fake.log"
    cd="$WORK/cd-$$"; status="$WORK/cd-status-$$"; discids="$WORK/discids-$$"; ar="$WORK/ar-$$"; lib="ripping-$$"
    mkdir -p "$cd" "$status" "$discids" "$ar" "$WORK/music/$lib"
    HEARTH_FAKE_DISCID_DIR="$discids" HEARTH_FAKE_AR_DIR="$ar" fake python3 tests/fakes/fake_covers.py 18610 "$WORK/covers-fake.log"
    export $(cover_env) HEARTH_ACCURATERIP=http://127.0.0.1:18610/ar HEARTH_CD_DEVICES=/dev/fakesr0 HEARTH_CD_STATUS_DIR="$status" HEARTH_FAKE_CD_DIR="$cd"
    HEARTH_CDINFO="python3 $ROOT/tests/fakes/fake_cdinfo.py" HEARTH_CDPARANOIA="python3 $ROOT/tests/fakes/fake_cdparanoia.py" HEARTH_EJECT="python3 $ROOT/tests/fakes/fake_eject.py" \
        server "$lib" "null_outputs = 1" "rescan_minutes = 0" "staging_dir = \"$WORK/staging-$SUITE-$$\""
    for v in $(cover_env) HEARTH_ACCURATERIP=x HEARTH_CD_STATUS_DIR=x HEARTH_FAKE_CD_DIR=x; do unset "${v%%=*}"; done
    export HEARTH_CD_DEVICES=""
    run python3 tests/api/ripping.py "$WORK/music/$lib" "$cd" "$status" "$discids" "$ar"
}
suite_rippinggui() {
    : > "$WORK/covers-fake.log"
    cd="$WORK/cd-$SUITE-$$"; status="$WORK/cd-status-$SUITE-$$"; discids="$WORK/discids-$SUITE-$$"
    mkdir -p "$cd" "$status" "$discids"
    HEARTH_FAKE_DISCID_DIR="$discids" HEARTH_FAKE_AR_DIR="$WORK/no-ar" fake python3 tests/fakes/fake_covers.py 18610 "$WORK/covers-fake.log"
    export $(cover_env) HEARTH_ACCURATERIP=http://127.0.0.1:18610/ar HEARTH_CD_DEVICES=/dev/fakesr0 HEARTH_CD_STATUS_DIR="$status" HEARTH_FAKE_CD_DIR="$cd"
    HEARTH_CDINFO="python3 $ROOT/tests/fakes/fake_cdinfo.py" HEARTH_CDPARANOIA="python3 $ROOT/tests/fakes/fake_cdparanoia.py" HEARTH_EJECT="python3 $ROOT/tests/fakes/fake_eject.py" \
        server basic "null_outputs = 1" "rescan_minutes = 0" "staging_dir = \"$WORK/staging-$SUITE-$$\""
    for v in $(cover_env) HEARTH_ACCURATERIP=x HEARTH_CD_STATUS_DIR=x HEARTH_FAKE_CD_DIR=x; do unset "${v%%=*}"; done
    export HEARTH_CD_DEVICES=""
    RIP_CD="$cd" RIP_STATUS="$status" RIP_DISCIDS="$discids" run node tests/ui/ripping.mjs web
}
bridgecd_suite() { # $1: bridge binary, $2: endpoint port
    : > "$WORK/covers-fake.log"
    discids="$WORK/discids-$SUITE-$$"; ar="$WORK/ar-$SUITE-$$"; lib="$SUITE-$$"; staging="$WORK/staging-$SUITE-$$"
    mkdir -p "$discids" "$ar" "$WORK/music/$lib"
    HEARTH_FAKE_DISCID_DIR="$discids" HEARTH_FAKE_AR_DIR="$ar" fake python3 tests/fakes/fake_covers.py 18610 "$WORK/covers-fake.log"
    export $(cover_env) HEARTH_ACCURATERIP=http://127.0.0.1:18610/ar HEARTH_BRIDGE_CD_WAIT_S=$((6 * ${HEARTH_SLOW:-1}))
    server "$lib" "null_outputs = 1" "rescan_minutes = 0" "endpoint_port = $2" "staging_dir = \"$staging\""
    for v in $(cover_env) HEARTH_ACCURATERIP=x HEARTH_BRIDGE_CD_WAIT_S=x; do unset "${v%%=*}"; done
    HEARTH_EP_PORT=$2 HEARTH_BRIDGE_BIN="$1" RIP_DISCIDS="$discids" RIP_AR="$ar" RIP_STAGING="$staging" run python3 tests/api/bridgecd.py "$WORK" "$WORK/music/$lib"
}
suite_bridgecd() { bridgecd_suite "$ROOT/target/release/hearth-bridge" 19379; }
suite_bridgecdarm64() { export HEARTH_SLOW=4; bridgecd_suite "$ARM64/qemu/hearth-bridge" 19380; unset HEARTH_SLOW; }
# knob plan, phase 3: USB serial passthrough and flashing, fake devices on ptys, a test plugin
serialbridge_suite() { # $1: bridge binary, $2: endpoint port
    p="$WORK/serial-plugins-$SUITE-$$"; mkdir -p "$p/sertest"
    printf '%s\n' 'id = "sertest"' 'name = "Serial test"' 'version = "1.0.0"' 'hearth = 1' 'permissions = ["devices.serial"]' '[devices]' 'serial = ["303a:1001"]' > "$p/sertest/plugin.toml"
    export HEARTH_TEST_SERIAL=1
    server basic "null_outputs = 1" "endpoint_port = $2" "plugins_dir = \"$p\""
    unset HEARTH_TEST_SERIAL
    HEARTH_EP_PORT=$2 HEARTH_BRIDGE_BIN="$1" run python3 tests/api/serialbridge.py "$WORK"
}
suite_serialbridge() { serialbridge_suite "$ROOT/target/release/hearth-bridge" 19387; }
suite_serialbridgearm64() { export HEARTH_SLOW=4; serialbridge_suite "$ARM64/qemu/hearth-bridge" 19388; unset HEARTH_SLOW; }
# the knob's protocol framing: knobctl.py and the firmware's C framing compiled for this machine,
# byte for byte (no device, no server)
suite_knobproto() { URL=""; run sh -c 'python3 tools/knob/test_proto.py 2>&1 && echo ALL PASSED'; }
# knob plan, phase 4: the knob plugin (WASM) with a fake knob on a pty behind the real bridge
suite_knob() {
    if ! "$ROOT/tools/build_wasm_plugins.sh" plugins/knob > "$WORK/logs/knob-build.log" 2>&1; then
        FAILED="$FAILED $SUITE"; printf '  FAIL  %-10s building the plugin failed, see %s\n' "$SUITE" "$WORK/logs/knob-build.log"; return
    fi
    d="$WORK/plugins-knob-$$"; mkdir -p "$d/knob"
    cp "$ROOT/plugins/knob/plugin.toml" "$ROOT/plugins/knob/plugin.wasm" "$d/knob/"; cp -r "$ROOT/plugins/knob/web" "$d/knob/"
    server basic "null_outputs = 1" "endpoint_port = 19389" "plugins_dir = \"$d\""
    HEARTH_EP_PORT=19389 run python3 tests/api/knob.py "$WORK"
}
# automatic playlists, phases 2–5: the Mixes plugin (plugins/mixes, a WASM backend) on the
# "mixes" library (six artists in six genres), plays seeded into a database of its own; the
# radio tops up a silent virtual output
mixes_plugin_dir() {
    "$ROOT/tools/build_wasm_plugins.sh" plugins/mixes > "$WORK/logs/$SUITE-build.log" 2>&1 || return 1
    d="$WORK/plugins-mixes-$$-$SUITE"; mkdir -p "$d/mixes"
    cp "$ROOT/plugins/mixes/plugin.toml" "$ROOT/plugins/mixes/plugin.wasm" "$d/mixes/"; cp -r "$ROOT/plugins/mixes/web" "$ROOT/plugins/mixes/migrations" "$d/mixes/"
}
suite_mixes() {
    if ! mixes_plugin_dir; then
        FAILED="$FAILED $SUITE"; printf '  FAIL  %-10s building the plugin failed, see %s\n' "$SUITE" "$WORK/logs/$SUITE-build.log"; return
    fi
    data="$WORK/mixes-data-$$-$SUITE"; mkdir -p "$data"
    server mixes "null_outputs = 1" "plugins_dir = \"$d\"" "database = \"$data/hearth.db\""
    HEARTH_DB="$data/hearth.db" run python3 tests/api/mixes.py
}
suite_mixesgui() {
    if ! mixes_plugin_dir; then
        FAILED="$FAILED $SUITE"; printf '  FAIL  %-10s building the plugin failed, see %s\n' "$SUITE" "$WORK/logs/$SUITE-build.log"; return
    fi
    data="$WORK/mixes-data-$$-$SUITE"; mkdir -p "$data"
    server mixes "null_outputs = 1" "plugins_dir = \"$d\"" "database = \"$data/hearth.db\""
    HEARTH_DB="$data/hearth.db" run node tests/ui/mixes.mjs web
}
# For you's plugin rows in Home Assistant's media browser and on the knob
suite_mixesha() {
    if ! mixes_plugin_dir; then
        FAILED="$FAILED $SUITE"; printf '  FAIL  %-10s building the plugin failed, see %s\n' "$SUITE" "$WORK/logs/$SUITE-build.log"; return
    fi
    data="$WORK/mixes-data-$$-$SUITE"; mkdir -p "$data"
    server mixes "null_outputs = 1" "plugins_dir = \"$d\"" "database = \"$data/hearth.db\""
    run python3 tests/ha/run.py test_mixes.py
}
# room correction plan, part B: the room correction plugin (plugins/roomcorrection, a WASM
# backend): silent virtual outputs that record their levels, a test tone as the server's live
# input (the "USB mic"), a database folder of its own for the plugin's measurements
rc_plugin_dir() {
    "$ROOT/tools/build_wasm_plugins.sh" plugins/roomcorrection > "$WORK/logs/$SUITE-build.log" 2>&1 || return 1
    d="$WORK/plugins-rc-$$-$SUITE"; mkdir -p "$d/roomcorrection"
    cp "$ROOT/plugins/roomcorrection/plugin.toml" "$ROOT/plugins/roomcorrection/plugin.wasm" "$d/roomcorrection/"
    cp -r "$ROOT/plugins/roomcorrection/web" "$ROOT/plugins/roomcorrection/migrations" "$d/roomcorrection/"
    echo "$d"
}
suite_roomcorrection() {
    d=$(rc_plugin_dir) || { FAILED="$FAILED $SUITE"; printf '  FAIL  %-10s building the plugin failed, see %s\n' "$SUITE" "$WORK/logs/$SUITE-build.log"; return; }
    data="$WORK/rc-data-$$"; mkdir -p "$data"
    HEARTH_TEST_LEVELS=1 HEARTH_CAPTURE_CMD=$TONE server long "null_outputs = 2" "capture = true" "plugins_dir = \"$d\"" "database = \"$data/hearth.db\""
    run python3 tests/api/roomcorrection.py
}
# level match plan: a Sonos stereo pair's sides matched by measuring (the plugin, the fake Sonos)
suite_levelmatch() {
    d=$(rc_plugin_dir) || { FAILED="$FAILED $SUITE"; printf '  FAIL  %-10s building the plugin failed, see %s\n' "$SUITE" "$WORK/logs/$SUITE-build.log"; return; }
    data="$WORK/lm-data-$$"; mkdir -p "$data"
    fake python3 tests/fakes/fake_sonos.py "$WORK/sonos-fake.json"
    server basic "null_outputs = 1" "upnp = true" 'upnp_allow = ["127.0.0.1"]' "$SONOS_DEVICES" "plugins_dir = \"$d\"" "database = \"$data/hearth.db\""
    sleep 4
    run python3 tests/api/levelmatch.py "$WORK/sonos-fake.json"
}
suite_levelmatchgui() {
    d=$(rc_plugin_dir) || { FAILED="$FAILED $SUITE"; printf '  FAIL  %-10s building the plugin failed, see %s\n' "$SUITE" "$WORK/logs/$SUITE-build.log"; return; }
    data="$WORK/lmgui-data-$$"; mkdir -p "$data"
    fake python3 tests/fakes/fake_sonos.py "$WORK/sonos-fake.json"
    server basic "null_outputs = 1" "upnp = true" 'upnp_allow = ["127.0.0.1"]' "$SONOS_DEVICES" "plugins_dir = \"$d\"" "database = \"$data/hearth.db\""
    sleep 4
    run node tests/ui/levelmatch.mjs web
}
suite_roomcorrectiongui() {
    d=$(rc_plugin_dir) || { FAILED="$FAILED $SUITE"; printf '  FAIL  %-10s building the plugin failed, see %s\n' "$SUITE" "$WORK/logs/$SUITE-build.log"; return; }
    data="$WORK/rcgui-data-$$"; mkdir -p "$data"
    server basic "null_outputs = 1" "plugins_dir = \"$d\"" "database = \"$data/hearth.db\""
    run node tests/ui/roomcorrection.mjs web
}
# knob plan, phase 5: the knob driving a bridge's screen (the plugin's web part on a kiosk page;
# its backend's messages sent by a test-only route)
suite_knobnavgui() {
    if ! "$ROOT/tools/build_wasm_plugins.sh" plugins/knob > "$WORK/logs/knobnav-build.log" 2>&1; then
        FAILED="$FAILED $SUITE"; printf '  FAIL  %-10s building the plugin failed, see %s\n' "$SUITE" "$WORK/logs/knobnav-build.log"; return
    fi
    d="$WORK/plugins-knobnav-$$"; mkdir -p "$d/knob"
    cp "$ROOT/plugins/knob/plugin.toml" "$ROOT/plugins/knob/plugin.wasm" "$d/knob/"; cp -r "$ROOT/plugins/knob/web" "$d/knob/"
    export HEARTH_TEST_PLUGIN_MESSAGES=1
    server basic "null_outputs = 2" "plugins_dir = \"$d\""
    unset HEARTH_TEST_PLUGIN_MESSAGES
    run node tests/ui/knobnav.mjs web
}
suite_eqpresets() { server basic "null_outputs = 1"; run python3 tests/api/eqpresets.py; }
suite_eqpresetsgui() { server basic "null_outputs = 1"; run node tests/ui/eqpresets.mjs web; }
suite_eqassign() { fake $MPD_FAKE; server long "null_outputs = 1" 'mpd_hosts = ["127.0.0.1:16600"]'; run node tests/api/eqassign.mjs "$WORK/mpd-fake.json"; }
suite_eqassigngui() { server basic "null_outputs = 2"; run node tests/ui/eqassign.mjs web; }
# multi-user phase 9: per-user album and track EQ (levels at the fake speaker; the EQ window)
suite_eqown() { fake $MPD_FAKE; server long "null_outputs = 1" 'mpd_hosts = ["127.0.0.1:16600"]'; run node tests/api/eqown.mjs "$WORK/mpd-fake.json"; }
suite_correction() { fake $MPD_FAKE; server long "null_outputs = 1" 'mpd_hosts = ["127.0.0.1:16600"]'; run node tests/api/correction.mjs "$WORK/mpd-fake.json"; }
suite_correctiongui() { server basic "null_outputs = 2"; run node tests/ui/correction.mjs web; }
suite_speakersetup() { server basic "null_outputs = 2"; run node tests/api/speakersetup.mjs; }
suite_fir() { fake $MPD_FAKE; server long "null_outputs = 1" 'mpd_hosts = ["127.0.0.1:16600"]'; run node tests/api/fir.mjs "$WORK/mpd-fake.json"; }
suite_eqowngui() { server basic "null_outputs = 2"; run node tests/ui/eqown.mjs web; }
suite_recognize() {
    : > "$WORK/covers-fake.log"
    fake python3 tests/fakes/fake_covers.py 18610 "$WORK/covers-fake.log"
    export HEARTH_RECOGNIZE_SCALE=20; server basic "null_outputs = 1" "endpoint_port = 19372"; unset HEARTH_RECOGNIZE_SCALE
    HEARTH_EP_PORT=19372 run python3 tests/api/recognize.py "$WORK"
}
suite_recognizegui() { server basic "null_outputs = 1" "endpoint_port = 19373"; export WORK; HEARTH_EP_PORT=19373 run node tests/ui/recognize.mjs web; }
suite_appmediagui() { server basic "null_outputs = 1"; run node tests/ui/appmedia.mjs web; }
suite_recognizephone() { server basic "null_outputs = 1" "endpoint_port = 19374"; HEARTH_EP_PORT=19374 run python3 tests/api/recognizephone.py; }
suite_history() { server basic "null_outputs = 1" "endpoint_port = 19375"; HEARTH_EP_PORT=19375 run python3 tests/api/history.py; }
suite_historygui() { server basic "null_outputs = 1" "endpoint_port = 19376"; HEARTH_EP_PORT=19376 run node tests/ui/history.mjs web; }
suite_acoustid() {
    : > "$WORK/covers-fake.log"; : > "$WORK/fpcalc.log"
    fake python3 tests/fakes/fake_covers.py 18610 "$WORK/covers-fake.log"
    record="ffmpeg -loglevel quiet -re -f lavfi -i \"aevalsrc='0.3*(lt(mod(t,22.5),6)*sin(2*PI*440*t)+between(mod(t,22.5),7.5,13.5)*sin(2*PI*660*t)+between(mod(t,22.5),15,21)*sin(2*PI*880*t))':s=48000:c=stereo\" -ac 2 -f s16le -"
    export $(cover_env) HEARTH_ACOUSTID_API=http://127.0.0.1:18610/acoustid HEARTH_FPCALC="$ROOT/tests/fakes/fake_fpcalc.py" HEARTH_FAKE_FPCALC_LOG="$WORK/fpcalc.log" HEARTH_RECOGNIZE_SCALE=20
    HEARTH_CAPTURE_CMD="$record" server basic "null_outputs = 1" "capture = true"
    for v in $(cover_env) HEARTH_ACOUSTID_API=x HEARTH_FPCALC=x HEARTH_FAKE_FPCALC_LOG=x HEARTH_RECOGNIZE_SCALE=x; do unset "${v%%=*}"; done
    run python3 tests/api/acoustid.py "$WORK/covers-fake.log" "$WORK/fpcalc.log"
}
suite_acoustidgui() {
    : > "$WORK/covers-fake.log"; : > "$WORK/fpcalc.log"
    fake python3 tests/fakes/fake_covers.py 18610 "$WORK/covers-fake.log"
    record="ffmpeg -loglevel quiet -re -f lavfi -i \"aevalsrc='0.3*(lt(mod(t,22.5),6)*sin(2*PI*440*t)+between(mod(t,22.5),7.5,13.5)*sin(2*PI*660*t)+between(mod(t,22.5),15,21)*sin(2*PI*880*t))':s=48000:c=stereo\" -ac 2 -f s16le -"
    export $(cover_env) HEARTH_ACOUSTID_API=http://127.0.0.1:18610/acoustid HEARTH_FPCALC="$ROOT/tests/fakes/fake_fpcalc.py" HEARTH_FAKE_FPCALC_LOG="$WORK/fpcalc.log" HEARTH_RECOGNIZE_SCALE=20
    HEARTH_CAPTURE_CMD="$record" server basic "null_outputs = 1" "capture = true"
    for v in $(cover_env) HEARTH_ACOUSTID_API=x HEARTH_FPCALC=x HEARTH_FAKE_FPCALC_LOG=x HEARTH_RECOGNIZE_SCALE=x; do unset "${v%%=*}"; done
    run node tests/ui/acoustid.mjs web
}
suite_plays() {
    fake python3 tests/fakes/fake_services.py "$WORK/music/radio.mp3" "$WORK/services-fake.json"
    export HEARTH_PLAYS_SCALE=10; server basic "null_outputs = 2"; unset HEARTH_PLAYS_SCALE
    run python3 tests/api/plays.py
}
# offline plan: the phone plays on its own (files, resolving, plays from the phone)
suite_offline() { export HEARTH_PLAYS_SCALE=10; server basic "null_outputs = 1"; unset HEARTH_PLAYS_SCALE; run python3 tests/api/offline.py; }
suite_phoneplaygui() { server basic "null_outputs = 1"; run node tests/ui/phoneplay.mjs web; }
suite_playsgui() { export HEARTH_PLAYS_SCALE=10; server basic "null_outputs = 1"; unset HEARTH_PLAYS_SCALE; run node tests/ui/plays.mjs web; }
suite_media() {
    export HEARTH_PLAYS_SCALE=10
    HEARTH_CAPTURE_CMD="$TONE" server basic "null_outputs = 1" "capture = true"
    unset HEARTH_PLAYS_SCALE
    run python3 tests/api/media.py
}
suite_mediagui() { HEARTH_CAPTURE_CMD="$TONE" server basic "null_outputs = 1" "capture = true"; run node tests/ui/media.mjs web; }
suite_upnextgui() { server basic "null_outputs = 1"; run node tests/ui/upnext.mjs web; }
suite_reports() {
    export TZ=UTC; server basic "null_outputs = 1"; unset TZ
    TZ=UTC run python3 tests/api/reports.py "$WORK/$SUITE-$$.db"
}
suite_yeargui() { server basic "null_outputs = 2"; export REPORTS_DB="$WORK/$SUITE-$$.db"; run node tests/ui/year.mjs web; unset REPORTS_DB; }
suite_reportsgui() { server basic "null_outputs = 1"; export REPORTS_DB="$WORK/$SUITE-$$.db"; run node tests/ui/reports.mjs web; unset REPORTS_DB; }
cover_env() { echo "HEARTH_MB_API=http://127.0.0.1:18610/mb HEARTH_COVER_CAA=http://127.0.0.1:18610/caa HEARTH_COVER_ITUNES=http://127.0.0.1:18610/itunes HEARTH_COVER_DEEZER=http://127.0.0.1:18610/deezer HEARTH_COVER_DISCOGS=http://127.0.0.1:18610/discogs"; }
suite_covers() {
    : > "$WORK/covers-fake.log"
    fake python3 tests/fakes/fake_covers.py 18610 "$WORK/covers-fake.log"
    export $(cover_env); server basic "null_outputs = 1" "rescan_minutes = 0"
    for v in $(cover_env); do unset "${v%%=*}"; done
    run python3 tests/api/covers.py "$WORK/covers-fake.log"
}
suite_coversgui() {
    : > "$WORK/covers-fake.log"
    fake python3 tests/fakes/fake_covers.py 18610 "$WORK/covers-fake.log"
    export $(cover_env); server basic "null_outputs = 1" "rescan_minutes = 0"
    for v in $(cover_env); do unset "${v%%=*}"; done
    run node tests/ui/covers.mjs web
}
suite_tagextras() { server basic "null_outputs = 1"; run python3 tests/api/tagextras.py; }
suite_tagextrasgui() { server basic "null_outputs = 1"; run node tests/ui/tagextras.mjs web; }
suite_kioskgui() { server basic "null_outputs = 3" "endpoint_port = 19371"; HEARTH_EP_PORT=19371 run node tests/ui/kiosk.mjs web; }
# The Pi image's first-boot setup and scripts (no server, no Pi).
suite_piimage()  { URL=""; run python3 tests/pi/test_setup.py; }
suite_parity()   { server basic "null_outputs = 1" "endpoint_port = 19358" "music_dirs = [\"$WORK/music/basic\", \"$WORK/music/info\"]"; HEARTH_EP_PORT=19358 run python3 tests/api/parity.py "$WORK"; }
suite_waveeditorgui() {
    d="$WORK/themes-waveeditor-$$"; mkdir -p "$d"; cp -r "$ROOT/themes/." "$d/"
    server long "null_outputs = 1" "themes_dir = \"$d\""; run node tests/ui/waveeditor.mjs web
}
suite_wavejs()   { run node tests/ui/wavejs.mjs; }
suite_wavegui()  {
    d="$WORK/themes-wavegui-$$"; mkdir -p "$d"; cp -r "$ROOT/themes/." "$d/"
    server basic "null_outputs = 1" "themes_dir = \"$d\""; run node tests/ui/wave.mjs web
}
suite_login()    { server basic "null_outputs = 1" 'access_key = "test-key-123"'; HEARTH_TEST_KEY=test-key-123 run node tests/ui/login.mjs web; }
# multi-user phase 1: accounts (an open server; this machine outside the home network; an old server with the shared key)
suite_users()    { server basic "null_outputs = 1" "endpoint_port = 19378"; HEARTH_DB="$WORK/$SUITE-$$.db" HEARTH_EP_PORT=19378 run python3 tests/api/users.py main "$ROOT"; }
suite_usersaway() { server basic "null_outputs = 1" "endpoint_port = 19379" 'guest_networks = ["10.99.0.0/16"]'; HEARTH_EP_PORT=19379 run python3 tests/api/users.py away "$ROOT"; }
suite_usersupgrade() { server basic "null_outputs = 1" "endpoint_port = 19380" 'access_key = "old-key-77"'; HEARTH_TEST_KEY=old-key-77 HEARTH_EP_PORT=19380 run python3 tests/api/users.py upgrade "$ROOT"; }
suite_usersgui() { server basic "null_outputs = 1"; run node tests/ui/users.mjs web; }
# drag and drop in queues and playlists; artist pictures
suite_reorder()  { server basic "null_outputs = 1" "music_dirs = [\"$WORK/music/basic\", \"$WORK/music/long\"]"; run python3 tests/api/reorder.py; }
suite_reordergui() { server basic "null_outputs = 1" "music_dirs = [\"$WORK/music/basic\", \"$WORK/music/long\"]"; run node tests/ui/reorder.mjs web; }
# multi-user phase 2: every route as every role, the playback rules, the matrix
suite_permissions() { server basic "null_outputs = 1" "music_dirs = [\"$WORK/music/basic\", \"$WORK/music/long\"]"; run python3 tests/api/permissions.py "$ROOT"; }
suite_permissionsgui() { server basic "null_outputs = 1" "music_dirs = [\"$WORK/music/basic\", \"$WORK/music/long\"]"; run node tests/ui/permissions.mjs web; }
# finalization plan, phase 3: the upgrade path. The previous release's server (its release
# archive from GitHub, downloaded once into $WORK and checked against SHA256SUMS, or
# HEARTH_PREV_ARCHIVE) sets up a database; this server opens it (tests/api/upgrade.py)
PREV_VERSION=0.9.0-rc.1
suite_upgrade() {
    prev="$WORK/prev-$PREV_VERSION"
    if [ ! -x "$prev/hearth" ]; then
        a="$WORK/hearth-$PREV_VERSION-linux-x86_64.tar.gz"
        if [ -n "${HEARTH_PREV_ARCHIVE:-}" ]; then cp "$HEARTH_PREV_ARCHIVE" "$a"
        else
            u="https://github.com/RomanoZumbe/Hearth/releases/download/v$PREV_VERSION"
            curl -fsSL -o "$a" "$u/hearth-$PREV_VERSION-linux-x86_64.tar.gz" && curl -fsSL -o "$a.sums" "$u/SHA256SUMS" \
                && (cd "$WORK" && grep " hearth-$PREV_VERSION-linux-x86_64.tar.gz\$" "$a.sums" | sha256sum -c --quiet -) \
                || { rm -f "$a"; FAILED="$FAILED $SUITE"; printf '  FAIL  %-10s could not get the %s release archive (network, or set HEARTH_PREV_ARCHIVE)\n' "$SUITE" "$PREV_VERSION"; return; }
        fi
        mkdir -p "$prev" && tar -xzf "$a" -C "$prev" --strip-components=1
    fi
    URL=""; run python3 tests/api/upgrade.py "$prev/hearth" "$prev/web" "$BIN" "$ROOT/web" "$WORK" "$WORK/music" "$ROOT"
}
# finalization plan, phase 3: every route of every module as every kind of caller (and nobody)
# against the permission table; the example Links plugin on for the plugin routes; online
# services pointed at a closed port (nothing leaves this machine)
suite_permmatrix() {
    d=$(plugins_dir matrix)
    HEARTH_MB_API=http://127.0.0.1:9/mb HEARTH_RADIO_API=http://127.0.0.1:9/radio HEARTH_COVER_CAA=http://127.0.0.1:9/caa HEARTH_COVER_ITUNES=http://127.0.0.1:9/itunes \
    HEARTH_COVER_DEEZER=http://127.0.0.1:9/deezer HEARTH_COVER_DISCOGS=http://127.0.0.1:9/discogs HEARTH_TIDAL_API=http://127.0.0.1:9/tidal HEARTH_SPOTIFY_API=http://127.0.0.1:9/spotify \
        server basic "null_outputs = 1" "plugins_dir = \"$d\""
    run python3 tests/api/permmatrix.py "$ROOT"
}
# multi-user phase 3: collaborative queue and playlists (ids, owners, visibility, several people at once, live)
suite_collab()   { server basic "null_outputs = 1" "music_dirs = [\"$WORK/music/basic\", \"$WORK/music/long\"]"; run python3 tests/api/collab.py; }
suite_collabgui() { server basic "null_outputs = 1" "music_dirs = [\"$WORK/music/basic\", \"$WORK/music/long\"]"; run node tests/ui/collab.mjs web; }
# multi-user phase 4: statistics per person and about the people (a fixture of plays in the database)
suite_people()   { server basic "null_outputs = 1" "music_dirs = [\"$WORK/music/basic\", \"$WORK/music/long\"]"; HEARTH_DB="$WORK/$SUITE-$$.db" run python3 tests/api/people.py; }
suite_peoplegui() { server basic "null_outputs = 1" "music_dirs = [\"$WORK/music/basic\", \"$WORK/music/long\"]"; HEARTH_DB="$WORK/$SUITE-$$.db" run node tests/ui/people.mjs web; }
# multi-user phase 5: party mode and requests (turns, votes, approving, auto-approve)
suite_party()    { server basic "null_outputs = 1" "music_dirs = [\"$WORK/music/basic\", \"$WORK/music/long\"]"; run python3 tests/api/party.py; }
suite_partygui() { server basic "null_outputs = 1" "music_dirs = [\"$WORK/music/basic\", \"$WORK/music/long\"]"; run node tests/ui/party.mjs web; }
# multi-user phase 6: favourites, preferences and "For you" per person
suite_foryou()   { server basic "null_outputs = 1" "music_dirs = [\"$WORK/music/basic\", \"$WORK/music/long\"]"; HEARTH_DB="$WORK/$SUITE-$$.db" run python3 tests/api/foryou.py; }
suite_foryougui() { server basic "null_outputs = 1" "music_dirs = [\"$WORK/music/basic\", \"$WORK/music/long\"]"; HEARTH_DB="$WORK/$SUITE-$$.db" run node tests/ui/foryou.mjs web; }
# multi-user phase 7: zone permissions and limits (view only, highest volume, quiet hours)
# multi-user phase 10: shared listening sessions (short times for ending and idling)
suite_sessions()    { HEARTH_SESSION_END_SECS=6 HEARTH_SESSION_IDLE_SECS=10 server basic "null_outputs = 2" "music_dirs = [\"$WORK/music/basic\", \"$WORK/music/long\"]"; run python3 tests/api/sessions.py; }
suite_sessionsgui() { server basic "null_outputs = 2" "music_dirs = [\"$WORK/music/basic\", \"$WORK/music/long\"]"; run node tests/ui/sessions.mjs web; }
# multi-user phase 11: the admin change log, with undo
suite_changelog()    { server basic "null_outputs = 1" "music_dirs = [\"$WORK/music/basic\", \"$WORK/music/long\"]"; run python3 tests/api/changelog.py; }
suite_changeloggui() { server basic "null_outputs = 1" "music_dirs = [\"$WORK/music/basic\", \"$WORK/music/long\"]"; run node tests/ui/changelog.mjs web; }
suite_zonelimits()    { server basic "null_outputs = 2" "music_dirs = [\"$WORK/music/basic\", \"$WORK/music/long\"]"; run python3 tests/api/zonelimits.py; }
# multi-user phase 8: avatars, the activity feed, "your song is up next"
suite_activity()    { server basic "null_outputs = 1" "music_dirs = [\"$WORK/music/basic\", \"$WORK/music/long\"]"; run python3 tests/api/activity.py; }
suite_activitygui() { server basic "null_outputs = 1" "music_dirs = [\"$WORK/music/basic\", \"$WORK/music/long\"]"; run node tests/ui/activity.mjs web; }
suite_zonelimitsgui() { server basic "null_outputs = 2" "music_dirs = [\"$WORK/music/basic\", \"$WORK/music/long\"]"; run node tests/ui/zonelimits.mjs web; }
# Home Assistant plan, phase 1: server id, zone homes, link requests, playing an address, save/restore
suite_links()    { server basic "null_outputs = 2" "music_dirs = [\"$WORK/music/basic\", \"$WORK/music/long\"]"; run python3 tests/api/links.py "$WORK/music"; }
suite_linksgui() { server basic "null_outputs = 1"; run node tests/ui/links.mjs web; }
# Home Assistant plan, phases 2–3: the integration in HA's own test harness (tests/ha; skipped
# when it isn't installed, see tests/ha/requirements.txt), against a server without users
# (players, library, services) and one with users (linking, tokens, reauth)
suite_ha()       { HEARTH_TEST_DRAFTS=1 server basic "null_outputs = 2" "music_dirs = [\"$WORK/music/basic\", \"$WORK/music/long\"]"; run python3 tests/ha/run.py test_players.py test_library.py test_announce.py; }
suite_announce() { HEARTH_TEST_LEVELS=1 server long "null_outputs = 2"; run python3 tests/api/announce.py; }
# a zone's announcement settings in Settings → Zones (nothing is played)
suite_announcegui() { server basic "null_outputs = 2"; run node tests/ui/announce.mjs web; }
# playback fine-tuning phases 3-4: the peak limiter and loudness-matched EQ/correction, measured on noise shaped like the reference music spectrum (pink, -3 dB/oct more above 1 kHz) at a virtual output
suite_leveling() { HEARTH_TEST_LEVELS=1 HEARTH_CAPTURE_CMD="ffmpeg -loglevel quiet -re -f lavfi -i \"anoisesrc=color=pink:amplitude=0.6:sample_rate=48000:seed=7,firequalizer=gain='if(gt(f,1000),-4.342945*log(f/1000),0)'\" -ac 2 -f s16le -" server long "null_outputs = 1" "capture = true"; run python3 tests/api/leveling.py; }
suite_halogin()  { server basic "null_outputs = 1"; run python3 tests/ha/run.py test_login.py; }
# Home Assistant's players as outputs (HA plan phase 5), against a fake HA (REST + WebSocket)
suite_haoutputs() {
    fake python3 tests/fakes/fake_ha.py "$WORK/ha-fake.json" 18700
    server long
    run python3 tests/api/haoutputs.py "$WORK/ha-fake.json" "$WORK/logs/$SUITE-server.log"
}
# the server's own system audio shows what its desktop player plays (fake busctl, a tone as the capture)
suite_localmedia() {
    m="$WORK/localmedia-mpris.json"; echo '{"players": []}' > "$m"
    export HEARTH_CAPTURE_CMD="ffmpeg -loglevel quiet -re -f lavfi -i sine=frequency=440:sample_rate=48000 -ac 2 -f s16le -" HEARTH_BUSCTL="$ROOT/tests/fakes/fake_busctl.py" HEARTH_FAKE_MPRIS="$m"
    server basic "null_outputs = 1" "capture = true"
    unset HEARTH_CAPTURE_CMD
    run python3 tests/api/localmedia.py; export HEARTH_FAKE_MPRIS="$NO_MPRIS"
}

ALL="client shutdown settingsnavgui themes cardsgui profilesgui iconsgui layoutgui themeeditorgui pagemotiongui themeassets zones layout range rangeapi persist auth login users usersaway usersupgrade usersgui reorder reordergui localmedia permissions permmatrix upgrade permissionsgui collab collabgui people peoplegui party partygui foryou foryougui zonelimits zonelimitsgui activity activitygui eqown eqowngui correction correctiongui speakersetup fir sessions sessionsgui changelog changeloggui links linksgui ha halogin haoutputs announce announcegui library tags tagsgui query searchgui pluginsearchgui librarygui timers timersgui calibrate cast netbuffer buffering leveling signalpath signalpathgui health analysis analysisgui soundfeatures flac webendpoint browserext extensiongui extensionfirefoxgui webplayer thisbrowsergui https httpsbad mpd eqapi eq capture inputs inputsgui bridge bridgeprog volume exclusive bridgesgui parity kiosk kioskgui albumheadgui inputsviewgui npcolorsgui vujs vugui zonectlgui tagextras tagextrasgui covers coversgui metaedit metaeditgui suggestions metamulti metamultigui writeback writebackgui drafts draftsgui recording recordinggui draftedit drafteditgui ripping rippinggui bridgecd serialbridge knobproto eqpresets eqpresetsgui eqassign eqassigngui recognize recognizephone history historygui acoustid acoustidgui plays playsgui offline phoneplaygui media mediagui upnextgui reports reportsgui yeargui recognizegui appmediagui screen bridgeupdate controls serverpi piimage snapcast snapcastgui groupsync groupsyncgui wavejs wavegui waveeditorgui waves services spotify spotifydevices spotifygui spotifyplay spotifyplaygui spotifylibrary spotifylibrarygui spotifyqueue pair pluginpointsgui plugins pluginsgui pluginsafegui milkdropgui pluginstabsgui builtins builtinsgui setup setupgui updates"
[ "${ONLINE:-0}" = 1 ] && ALL="$ALL details"
[ -x "$ROOT/target/arm64/qemu/hearth-bridge" ] && command -v qemu-aarch64 > /dev/null && ALL="$ALL bridgearm64 kioskarm64 bridgeupdatearm64 controlsarm64 serverarm64 bridgecdarm64 serialbridgearm64"
# suites that need Docker (a headless browser for screenshots, the WASM plugin builds)
DOCKER_SUITES="layoutshots e2ecrawl e2eflow wasmplugins wasmhooks mcp knob knobnavgui roomcorrection roomcorrectiongui levelmatch levelmatchgui mixes mixesgui mixesha"
case "${HEARTH_DOCKER:-auto}" in
    0) ;;
    only) ALL="$DOCKER_SUITES" ;;
    *) docker info > /dev/null 2>&1 && ALL="$ALL $DOCKER_SUITES" ;;
esac
# The "local" group: suites only for this machine, left out with HEARTH_CI=1. The Pi builds
# under qemu, and suites that measure timing closely (sync within milliseconds, buffers riding
# out stalls), which shared CI runners with 2-4 cores can't hold reliably.
LOCAL="bridgearm64 kioskarm64 bridgeupdatearm64 controlsarm64 serverarm64 bridgecdarm64 serialbridgearm64 groupsync cast"
if [ -n "${HEARTH_CI:-}" ]; then
    keep=""; for t in $ALL; do case " $LOCAL " in *" $t "*) ;; *) keep="$keep $t" ;; esac; done; ALL=$keep
fi
# The Windows group (plan/windows.md): the server on fake devices and fakes that are Python or
# Node, no Linux tools. Library, playback on virtual outputs, zones, plugins (the zip unpacker),
# setup and paths, inputs, volume, accounts.
WINDOWS="client zones query library reorder permissions users plugins builtins setup volume exclusive inputs signalpathgui"
[ -n "${HEARTH_WINDOWS:-}" ] && ALL=$WINDOWS
SUITES=${*:-$ALL}
if [ -n "${HEARTH_SHARD:-}" ]; then
    i=${HEARTH_SHARD%/*}; n=${HEARTH_SHARD#*/}; k=0; keep=""
    for t in $SUITES; do k=$((k + 1)); [ $(( (k - i) % n )) -eq 0 ] && keep="$keep $t"; done
    SUITES=$keep
fi
if [ -n "$LIST_ONLY" ]; then
    for t in $SUITES; do echo "$t"; done
    exit 0
fi

if [ -z "${HEARTH_SKIP_UNIT:-}" ]; then
    say "unit tests"
    if cargo test --release -q --workspace --lib > "$WORK/logs/unit.log" 2>&1; then
        printf '  ok    %-10s %s passed\n' unit "$(grep -oE '[0-9]+ passed' "$WORK/logs/unit.log" | awk '{n += $1} END {print n}')"
    else
        FAILED="$FAILED unit"; printf '  FAIL  unit       see %s\n' "$WORK/logs/unit.log"
    fi
fi
say "suites"
for SUITE in $SUITES; do
    "suite_$SUITE"
    cleanup
done

echo
if [ -z "$FAILED" ]; then say "all passed:$PASSED"; else say "failed:$FAILED"; exit 1; fi
