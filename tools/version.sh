#!/bin/sh
# Print Hearth's version as the binaries report it (see crates/hearth-core/src/version.rs):
#   tools/version.sh          0.9.0-dev+<build id>   (a development build; build id: tools/build_id.sh)
#   HEARTH_RELEASE=1 ...      0.9.0                  (a release build)
#   tools/version.sh --base   0.9.0                  (just the number in Cargo.toml)
# Build scripts use it for the .version files of bridge builds (tools/publish_bridge.sh).
set -e
cd "$(dirname "$0")/.."
base=$(awk '/^\[workspace.package\]/{w=1; next} /^\[/{w=0} w && /^version *=/{gsub(/[" ]/, "", $0); sub(/^version=/, "", $0); print; exit}' Cargo.toml)
[ -n "$base" ] || { echo "no [workspace.package] version in Cargo.toml" >&2; exit 1; }
if [ "$1" = "--base" ] || [ "$HEARTH_RELEASE" = 1 ]; then
    echo "$base"
else
    echo "$base-dev+${HEARTH_BUILD:-$(tools/build_id.sh)}"
fi
