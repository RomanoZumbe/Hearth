#!/bin/sh
# The long run (finalization plan, phase 3): hours of busy, silent playback, watched for leaks
# and dropouts. Not part of tests/run.sh or CI.
#
#   tools/soak.sh [HOURS]          default 2 (2–4 recommended)
#   sg docker -c "tools/soak.sh 3" (Docker only to build the knob plugin's WASM if it's missing)
#
# A server of its own (a copy of target/release, so rebuilding meanwhile doesn't matter) with
# three silent virtual outputs, the generated test music, the knob plugin, and a real
# hearth-bridge with a virtual sound card and a fake knob on a pty (tools/soak.py starts it).
# Nothing reaches a real device: no sound cards, no UPnP/MPD/Cast discovery, no online lookups.
# Results in $HEARTH_SOAK_DIR (default ~/.cache/hearth-soak/<date>): soak.csv (a sample per
# minute: memory, threads, open files of server and bridge, dropouts), soak-summary.json, the
# logs. Exit status 1 when a check fails.
set -u
cd "$(dirname "$0")/.."
ROOT=$PWD
HOURS=${1:-2}
SECS=$(python3 -c "print(int(float('$HOURS') * 3600))")
DIR=${HEARTH_SOAK_DIR:-${XDG_CACHE_HOME:-$HOME/.cache}/hearth-soak/$(date +%Y%m%d-%H%M)}
mkdir -p "$DIR/bin" "$DIR/plugins"
cp target/release/hearth target/release/hearth-bridge "$DIR/bin/" || { echo "build first: cargo build --release" >&2; exit 1; }
[ -d "$DIR/music/long" ] || sh tests/gen_music.sh "$DIR/music" > /dev/null
if [ ! -f plugins/knob/plugin.wasm ]; then
    tools/build_wasm_plugins.sh plugins/knob > "$DIR/knob-build.log" 2>&1 || echo "note: the knob plugin couldn't be built (Docker?); running without it"
fi
if [ -f plugins/knob/plugin.wasm ]; then
    mkdir -p "$DIR/plugins/knob" && cp -r plugins/knob/plugin.toml plugins/knob/plugin.wasm plugins/knob/web "$DIR/plugins/knob/"
fi
PORT=$(python3 -c 'import socket; s=socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])')
EP=$(python3 -c 'import socket; s=socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])')
cat > "$DIR/hearth.toml" << EOF
listen = "127.0.0.1:$PORT"
music_dirs = ["$DIR/music/long", "$DIR/music/basic"]
database = "$DIR/hearth.db"
web_root = "$ROOT/web"
themes_dir = "$ROOT/themes"
plugins_dir = "$DIR/plugins"
null_outputs = 3
endpoint_port = $EP
local_outputs = false
upnp = false
mpd = false
cast = false
capture = false
inputs = false
online_artwork = false
online_info = false
online_genres = false
artist_news = false
audio_analysis = true
snapcast_announce = false
mdns_announce = false
update_check = false
bridge_builds = "$DIR/no-bridge-builds"
EOF
echo '{"players": []}' > "$DIR/no-mpris.json"
export HEARTH_CD_DEVICES="" HEARTH_UPDATE_CHECK=false HEARTH_BUSCTL="$ROOT/tests/fakes/fake_busctl.py" HEARTH_FAKE_MPRIS="$DIR/no-mpris.json"
"$DIR/bin/hearth" --config "$DIR/hearth.toml" > "$DIR/server.log" 2>&1 &
SPID=$!
trap 'kill $SPID 2> /dev/null' EXIT INT TERM
for _ in $(seq 1 100); do curl -sf "http://127.0.0.1:$PORT/api/status" > /dev/null && break; sleep 0.2; done
sleep 2
echo "soak: $HOURS h, server pid $SPID on port $PORT, results in $DIR"
HEARTH_BRIDGE_BIN="$DIR/bin/hearth-bridge" python3 tools/soak.py "http://127.0.0.1:$PORT" "$SPID" "$EP" "$SECS" "$DIR" | tee "$DIR/soak.log"
grep -c " ERROR " "$DIR/server.log" > /dev/null && echo "note: $(grep -c ' ERROR ' "$DIR/server.log") ERROR lines in $DIR/server.log"
tail -1 "$DIR/soak.log" | grep -q '"fail": 0'
