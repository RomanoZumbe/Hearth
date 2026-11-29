#!/bin/sh
# Check that every part of Hearth carries the one version from Cargo.toml
# ([workspace.package] version), as docs/releases.md describes. Exits non-zero on a mismatch.
# CI runs it; tools/bump_version.sh sets everything it checks.
#   tools/check_versions.sh            the tree
#   tools/check_versions.sh v1.2.3     ...and that this tag matches (release builds)
set -e
cd "$(dirname "$0")/.."
base=$(tools/version.sh --base)
fail=0
bad() { echo "check_versions: $*" >&2; fail=1; }

case "$base" in
    [0-9]*.[0-9]*.[0-9]*) ;;
    *) bad "Cargo.toml: \"$base\" is not a SemVer version (X.Y.Z)" ;;
esac
# the crates inherit it
for f in Cargo.toml crates/hearth-core/Cargo.toml crates/hearth-bridge/Cargo.toml; do
    awk '/^\[package\]/{p=1; next} /^\[/{p=0} p && /^version/' "$f" | grep -q 'version.workspace *= *true' \
        || bad "$f: [package] should say version.workspace = true"
done
# the lock file follows
for pkg in hearth hearth-core hearth-bridge; do
    v=$(awk -v n="$pkg" '$0=="name = \""n"\""{getline; gsub(/version = |"/, ""); print; exit}' Cargo.lock)
    [ "$v" = "$base" ] || bad "Cargo.lock: $pkg is $v, not $base (run cargo build or cargo update -w)"
done
# the Home Assistant integration
v=$(sed -n 's/.*"version": *"\([^"]*\)".*/\1/p' custom_components/hearth/manifest.json)
[ "$v" = "$base" ] || bad "custom_components/hearth/manifest.json: version $v, not $base"
# the Android app reads it from Cargo.toml (no number of its own)
grep -q 'versionName = hearthVersion' android/app/build.gradle.kts \
    || bad "android/app/build.gradle.kts: versionName should come from Cargo.toml (hearthVersion)"
# the changelog has a section for it (or for what's not released yet)
grep -qE "^## \[($base|Unreleased)\]" CHANGELOG.md || bad "CHANGELOG.md: no section for $base (or [Unreleased])"
# a release tag
if [ -n "$1" ]; then
    [ "$1" = "v$base" ] || bad "tag $1 doesn't match the version $base (expected v$base)"
    grep -qE "^## \[$base\]" CHANGELOG.md || bad "CHANGELOG.md: no section for $base"
fi
[ $fail = 0 ] && echo "versions: all $base"
exit $fail
