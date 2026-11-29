#!/bin/sh
# Set a new version for all of Hearth and prepare its release (docs/releases.md):
#   tools/bump_version.sh 0.10.0          set it, add its CHANGELOG section, commit "Release 0.10.0"
#   tools/bump_version.sh 0.10.0 --tag    ...and tag v0.10.0 here (pushing is up to you)
#   tools/bump_version.sh 0.10.0-rc.1     a release candidate (a GitHub pre-release)
# Sets: Cargo.toml ([workspace.package] version), Cargo.lock, the Home Assistant manifest.
# The Android app reads the number from Cargo.toml. The CHANGELOG section comes from git-cliff
# (Docker image, pinned below); write its short summary by hand before tagging (the script
# stops for it unless --tag is given with a summary already written).
# Needs a clean working tree and Docker.
set -e
cd "$(dirname "$0")/.."
CLIFF=orhunp/git-cliff:2.7.0
new=$1
tag=false
[ "$2" = "--tag" ] && tag=true
case "$new" in
    [0-9]*.[0-9]*.[0-9]*) ;;
    *) echo "usage: tools/bump_version.sh X.Y.Z[-rc.N] [--tag]" >&2; exit 2 ;;
esac
if [ -n "$(git status --porcelain --untracked-files=no)" ]; then
    echo "bump_version: commit or set aside your changes first" >&2; exit 1
fi
old=$(tools/version.sh --base)
echo "version: $old → $new"

# Cargo.toml: the [workspace.package] version only
awk -v v="$new" '/^\[workspace.package\]/{w=1} /^\[/{if ($0 != "[workspace.package]") w=0} w && /^version *=/{print "version = \"" v "\""; next} {print}' Cargo.toml > Cargo.toml.new
mv Cargo.toml.new Cargo.toml
cargo update -w --offline -q 2>/dev/null || cargo update -w -q
sed -i "s/\"version\": *\"[^\"]*\"/\"version\": \"$new\"/" custom_components/hearth/manifest.json

# CHANGELOG.md: the commits since the last release become this version's section
top=$(git rev-parse --show-toplevel)
common=$(git rev-parse --git-common-dir)
case "$common" in /*) ;; *) common="$top/$common" ;; esac
gitdir=$(git rev-parse --git-dir)
case "$gitdir" in /*) ;; *) gitdir="$top/$gitdir" ;; esac
docker run --rm -u "$(id -u):$(id -g)" -v "$top":/app -v "$common":"$common" -w /app -e GIT_DIR="$gitdir" \
    "$CLIFF" --tag "v$new" -o CHANGELOG.md
# a place for the hand-written summary right under the new heading
awk -v v="$new" '{print} index($0, "## [" v "]")==1 && !done {print ""; print "<!-- summary: what this release brings, in a few sentences (written by hand) -->"; done=1}' CHANGELOG.md > CHANGELOG.md.new
mv CHANGELOG.md.new CHANGELOG.md

tools/check_versions.sh
git add Cargo.toml Cargo.lock custom_components/hearth/manifest.json CHANGELOG.md
git commit -q -m "Release $new"
echo "committed: Release $new"
if $tag; then
    git tag -a "v$new" -m "Hearth $new"
    echo "tagged v$new (not pushed): git push origin main v$new"
else
    echo "next: write the summary in CHANGELOG.md (git commit --amend), then: git tag -a v$new -m \"Hearth $new\" && git push origin main v$new"
fi
