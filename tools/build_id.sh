#!/bin/sh
# The build id stamped into development builds (HEARTH_BUILD; the version becomes
# <version>-dev+<id>, see tools/version.sh): the git commit, plus the time for builds with
# uncommitted changes, so every build offered as an update has its own version.
cd "$(dirname "$0")/.."
id=$(git rev-parse --short HEAD 2>/dev/null || echo unknown)
if [ -n "$(git status --porcelain --untracked-files=no 2>/dev/null)" ]; then
    id="$id.d$(date +%Y%m%d%H%M%S)"
fi
echo "$id"
