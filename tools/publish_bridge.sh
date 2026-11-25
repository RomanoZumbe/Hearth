#!/bin/sh
# Offer the current bridge builds as updates: builds hearth-bridge for Raspberry Pis (arm64,
# tools/build_arm64.sh) and other x86-64 Linux machines (tools/build_bridge_portable.sh) and
# puts them in the server's bridge_builds folder (default target/bridge-builds):
#   hearth-bridge-aarch64, hearth-bridge-aarch64.version, hearth-bridge-x86_64, …
# Settings → Devices then shows "Update" for bridges running another version.
#   tools/publish_bridge.sh [DIR]          SKIP_BUILD=1: publish what was built last
set -e
cd "$(dirname "$0")/.."
DEST=${1:-target/bridge-builds}
if [ -z "$SKIP_BUILD" ]; then
    tools/build_arm64.sh > /dev/null
    tools/build_bridge_portable.sh > /dev/null
fi
mkdir -p "$DEST"
put() {  # dist folder, architecture
    [ -f "$1/hearth-bridge" ] && [ -f "$1/hearth-bridge.version" ] || { echo "no build in $1" >&2; return 0; }
    # file first, then its version: a server reading in between sees the old version (no offer)
    cp "$1/hearth-bridge" "$DEST/hearth-bridge-$2.tmp" && mv -f "$DEST/hearth-bridge-$2.tmp" "$DEST/hearth-bridge-$2"
    cp "$1/hearth-bridge.version" "$DEST/hearth-bridge-$2.version"
    echo "$2: $(cat "$DEST/hearth-bridge-$2.version")"
}
put target/arm64/dist aarch64
put target/portable/dist x86_64
