#!/bin/sh
# Smoke test of the Docker image (release plan, phase 3): build it (unless an image is given),
# start it with generated test music, and check that it answers, scans the music, lists the
# plugins that come with it and logs no errors. Silent: no host network (a mapped port
# instead), every device search and online lookup off. The container and its data volume are
# removed afterwards (--rm).
#   tools/docker_smoke.sh [IMAGE]
set -e
cd "$(dirname "$0")/.."
IMAGE=${1:-hearth-local:smoke}
if [ -z "$1" ]; then
    docker build --build-arg HEARTH_BUILD="$(tools/build_id.sh)" -t "$IMAGE" .
fi
WORK=$(mktemp -d "${TMPDIR:-/tmp}/hearth-smoke.XXXXXX")
sh tests/gen_music.sh "$WORK/music" > /dev/null
chmod -R a+rX "$WORK"
PORT=$(python3 -c 'import socket; s=socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])')
NAME=hearth-smoke-$$
docker run -d --rm --name "$NAME" -p "127.0.0.1:$PORT:9330" \
    -v "$WORK/music:/music:ro" \
    -e HEARTH_LOCAL_OUTPUTS=false -e HEARTH_UPNP=false -e HEARTH_MPD=false -e HEARTH_CAST=false \
    -e HEARTH_CAPTURE=false -e HEARTH_INPUTS=false -e HEARTH_ONLINE_ARTWORK=false -e HEARTH_ONLINE_INFO=false \
    -e HEARTH_ONLINE_GENRES=false -e HEARTH_ARTIST_NEWS=false -e HEARTH_UPDATE_CHECK=false -e HEARTH_MDNS_ANNOUNCE=false -e HEARTH_SNAPCAST_ANNOUNCE=false \
    -e HEARTH_ENDPOINT_PORT=0 -e HEARTH_NULL_OUTPUTS=1 \
    "$IMAGE" > /dev/null
trap 'docker stop "$NAME" > /dev/null 2>&1 || true' EXIT
URL="http://127.0.0.1:$PORT"
# from here on a failing check is counted, not the end of the script
set +e
fail=0
check() { if [ "$2" = 0 ]; then echo "PASS $1"; else echo "FAIL $1"; fail=$((fail + 1)); fi; }
ok=1
for _ in $(seq 1 120); do curl -fsS "$URL/api/status" > /dev/null 2>&1 && { ok=0; break; }; sleep 0.5; done
check "the server answers" $ok
ok=1
for _ in $(seq 1 60); do
    n=$(curl -fsS "$URL/api/status" | python3 -c 'import json,sys; print(json.load(sys.stdin)["library"]["tracks"])' 2> /dev/null || echo 0)
    [ "${n:-0}" -gt 0 ] && { ok=0; break; }; sleep 0.5
done
check "it scanned /music ($n tracks)" $ok
# the plugins the image ships (/opt/hearth/plugins), and those with a WASM backend
shipped=$(docker run --rm --entrypoint sh "$IMAGE" -c 'cd /opt/hearth/plugins && ls | sort | tr "\n" " "' | sed 's/ $//')
wasm=$(docker run --rm --entrypoint sh "$IMAGE" -c 'cd /opt/hearth/plugins && for p in *; do [ -f "$p/plugin.wasm" ] && echo "$p"; done | sort | tr "\n" " "' | sed 's/ $//')
if [ -z "$1" ]; then
    # built from this tree: every plugin in plugins/ is in it
    here=$(cd plugins && ls -d */ | tr -d / | sort | tr '\n' ' ' | sed 's/ $//')
    [ "$shipped" = "$here" ]; check "the image ships the plugins in plugins/ ($here)" $?
fi
plugins=$(curl -fsS "$URL/api/plugins" | python3 -c 'import json,sys; print(" ".join(sorted(p["id"] for p in json.load(sys.stdin)["plugins"])))')
[ -n "$plugins" ] && [ "$plugins" = "$shipped" ]; check "the plugins that come with it are installed: $plugins" $?
backend=$(curl -fsS "$URL/api/plugins" | python3 -c 'import json,sys; print(" ".join(sorted(p["id"] for p in json.load(sys.stdin)["plugins"] if p.get("backend"))))')
[ "$backend" = "$wasm" ]; check "…with their WASM backends: $backend" $?
curl -fsS "$URL/" | grep -q "<title>"; check "the web app is served" $?
st=$(curl -fsS "$URL/api/setup/state" | python3 -c 'import json,sys; print(json.load(sys.stdin)["done"])')
[ "$st" = True ]; check "with music it counts as set up" $?
logs=$(docker logs "$NAME" 2>&1)
echo "$logs" | grep -q "config: no file"; check "no config file needed" $?
echo "$logs" | grep -q "data folder: /data"; check "the data folder is /data" $?
! echo "$logs" | grep -q " ERROR "; check "no errors in the log" $?
docker exec "$NAME" sh -c 'test "$(stat -c %U /data/hearth.db)" = hearth && test "$(ps -o user= -p 1 2>/dev/null || stat -c %U /proc/1)" != root' 2> /dev/null; check "it runs as the hearth user and owns its data" $?
ok=1
for _ in $(seq 1 60); do [ "$(docker inspect -f '{{.State.Health.Status}}' "$NAME")" = healthy ] && { ok=0; break; }; sleep 1; done
check "the healthcheck says healthy" $ok
size=$(docker image inspect -f '{{.Size}}' "$IMAGE")
echo "image size: $((size / 1000000)) MB"
if [ "$fail" -gt 0 ]; then
    echo "--- log"; echo "$logs" | tail -30
fi
echo "{\"failures\": $fail}"
exit "$fail"
