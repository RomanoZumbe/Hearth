#!/bin/sh
# Smoke test of the Docker image (release plan, phase 3): build it (unless an image is given),
# start it with generated test music, and check that it answers, scans the music, lists the
# plugins that come with it and logs no errors. Silent: no host network (a mapped port
# instead), every device search and online lookup off. The container and its data volume are
# removed afterwards (--rm). With a bridge image (built here when no image is given) it also
# starts a bridge in the server container's network with a silent virtual card and checks that
# the server lists it, online, with the same version.
#   tools/docker_smoke.sh [IMAGE [BRIDGE_IMAGE]]
set -e
cd "$(dirname "$0")/.."
IMAGE=${1:-hearth-local:smoke}
BRIDGE=${2:-}
if [ -z "$1" ]; then
    # one build id for both (it carries a time stamp when the tree has changes)
    BUILD_ID=$(tools/build_id.sh)
    docker build --build-arg HEARTH_BUILD="$BUILD_ID" -t "$IMAGE" .
    BRIDGE=hearth-local:smoke-bridge
    docker build --build-arg HEARTH_BUILD="$BUILD_ID" --target bridge -t "$BRIDGE" .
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
    -e HEARTH_ENDPOINT_PORT=9331 -e HEARTH_NULL_OUTPUTS=1 \
    "$IMAGE" > /dev/null
trap 'docker stop "$NAME-bridge" "$NAME-bridge2" > /dev/null 2>&1 || true; docker stop "$NAME" > /dev/null 2>&1 || true' EXIT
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
# the bridge image: in the server container's network (the endpoint port isn't published), a
# silent virtual card, no inputs or system sound
if [ -n "$BRIDGE" ]; then
    docker run -d --rm --name "$NAME-bridge" --network "container:$NAME" "$BRIDGE" \
        --server 127.0.0.1 --id smoke --name "Smoke bridge" --device virtual > /dev/null
    ok=1
    for _ in $(seq 1 60); do
        b=$(curl -fsS "$URL/api/bridges" | python3 -c 'import json,sys; b=[x for x in json.load(sys.stdin) if x["id"]=="smoke" and x.get("online")]; print(b[0].get("version","?"), len(b[0].get("outputs",[]))) if b else None' 2> /dev/null)
        [ -n "$b" ] && [ "$b" != None ] && { ok=0; break; }; sleep 0.5
    done
    check "the bridge image connects: listed online ($b)" $ok
    sv=$(curl -fsS "$URL/api/status" | python3 -c 'import json,sys; print(json.load(sys.stdin)["version"])')
    [ "${b%% *}" = "$sv" ]; check "…with the server's version ($sv)" $?
    [ "${b##* }" = 1 ]; check "…and its virtual card as an output" $?
    blogs=$(docker logs "$NAME-bridge" 2>&1)
    ! echo "$blogs" | grep -q " ERROR "; check "no errors in the bridge's log" $?
    docker exec "$NAME-bridge" sh -c 'test "$(stat -c %U /proc/1)" = hearth' 2> /dev/null; check "the bridge runs as the hearth user" $?
    # no --id, in a bind-mounted folder Docker created (root-owned): it keeps its generated id there
    BD=$(mktemp -d "${TMPDIR:-/tmp}/hearth-smoke-bridge.XXXXXX"); docker run --rm -v "$BD:/data" --entrypoint chown "$BRIDGE" 0:0 /data
    docker run -d --rm --name "$NAME-bridge2" --network "container:$NAME" -v "$BD:/data" "$BRIDGE" --server 127.0.0.1 --name "Smoke bridge 2" --device virtual > /dev/null
    ok=1; for _ in $(seq 1 30); do docker exec "$NAME-bridge2" test -s /data/state.json 2> /dev/null && { ok=0; break; }; sleep 0.5; done
    check "…and keeps its id in /data, even a root-owned bind-mounted folder" $ok
    docker stop "$NAME-bridge2" > /dev/null 2>&1
    bsize=$(docker image inspect -f '{{.Size}}' "$BRIDGE")
    echo "bridge image size: $((bsize / 1000000)) MB"
else
    echo "(no bridge image given: bridge checks skipped)"
fi
size=$(docker image inspect -f '{{.Size}}' "$IMAGE")
echo "image size: $((size / 1000000)) MB"
if [ "$fail" -gt 0 ]; then
    echo "--- log"; echo "$logs" | tail -30
    [ -n "$BRIDGE" ] && { echo "--- bridge log"; docker logs "$NAME-bridge" 2>&1 | tail -30; }
fi
echo "{\"failures\": $fail}"
exit "$fail"
