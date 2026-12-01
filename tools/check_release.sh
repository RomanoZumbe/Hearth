#!/bin/sh
# Check a published release from the outside (finalization plan, phase 3), as someone who
# downloads it would:
#   1. download its assets (gh when it's there, else GitHub's public API with curl); the Pi image
#      (~850 MB) only with HEARTH_CHECK_PI=1;
#   2. verify SHA256SUMS (every asset listed, every sum right; the Pi image by its .sha256);
#   3. verify the build provenance attestations: `gh attestation verify` when gh is logged in,
#      else tools/release/verify_attestation.py (sigstore-python, through uv);
#   4. install the Linux x86_64 archive in a clean unprivileged container (tools/test_install.sh,
#      no network);
#   5. pull the Docker image and run it (tools/docker_smoke.sh against it), and verify the
#      image's attestation too.
# Nothing is published or changed on GitHub. Needs: curl, sha256sum, Docker usable by you,
# uv (or gh). Prints PASS/FAIL lines; exit status 1 on a failure.
#   tools/check_release.sh [VERSION]        default: 0.9.0-rc.1
#   sg docker -c "tools/check_release.sh 0.9.0-rc.1"
set -u
cd "$(dirname "$0")/.."
ROOT=$PWD
VERSION=${1:-0.9.0-rc.1}
TAG="v$VERSION"
REPO=${HEARTH_REPO:-romanozumbe/hearth}
IMAGE=${HEARTH_IMAGE:-ghcr.io/$(echo "$REPO" | tr 'A-Z' 'a-z')}
DIR=${HEARTH_RELEASE_CHECK_DIR:-${XDG_CACHE_HOME:-$HOME/.cache}/hearth-release-check/$TAG}
ASSETS="$DIR/assets"
fail=0
check() { if [ "$2" = 0 ]; then echo "PASS $1"; else echo "FAIL $1${3:+: $3}"; fail=$((fail + 1)); fi; }
say() { printf '\033[1m%s\033[0m\n' "$*"; }
gh_ok() { command -v gh > /dev/null 2>&1 && gh auth status > /dev/null 2>&1; }

say "release $TAG of $REPO"
# ---- 1. download (a fresh folder each time: downloads are data, never run from there)
rm -rf "$ASSETS"; mkdir -p "$ASSETS"
if gh_ok; then
    # by name (gh has no exclude pattern)
    names=$(gh release view "$TAG" -R "$REPO" --json assets -q '.assets[].name')
    for n in $names; do
        case "$n" in *.img.xz) [ "${HEARTH_CHECK_PI:-}" = 1 ] || continue ;; esac
        gh release download "$TAG" -R "$REPO" -D "$ASSETS" -p "$n" --clobber || fail=$((fail + 1))
    done
else
    curl -fsSL "https://api.github.com/repos/$REPO/releases/tags/$TAG" -o "$DIR/release.json" || { check "the release $TAG exists" 1; exit 1; }
    python3 -I -c 'import json,sys; [print(a["name"], a["browser_download_url"]) for a in json.load(open(sys.argv[1]))["assets"]]' "$DIR/release.json" > "$DIR/assets.txt"
    while read -r n url; do
        case "$n" in */* | .*) check "asset name $n" 1 "unexpected"; continue ;; esac
        case "$n" in *.img.xz) [ "${HEARTH_CHECK_PI:-}" = 1 ] || continue ;; esac
        curl -fsSL -o "$ASSETS/$n" "$url" || check "download $n" 1
    done < "$DIR/assets.txt"
fi
n=$(ls "$ASSETS" | wc -l)
check "downloaded the assets ($n: $(ls "$ASSETS" | tr '\n' ' '))" "$([ "$n" -ge 4 ] && echo 0 || echo 1)"

# ---- 2. checksums
cd "$ASSETS"
missing=""
for f in *; do
    case "$f" in SHA256SUMS | *.sha256 | *.img.xz) continue ;; esac
    grep -q "  $f\$" SHA256SUMS || missing="$missing $f"
done
check "every asset is listed in SHA256SUMS" "$([ -z "$missing" ] && echo 0 || echo 1)" "$missing"
out=$(sha256sum -c SHA256SUMS 2>&1); check "sha256sum -c SHA256SUMS" $? "$out"
for s in *.img.xz.sha256; do
    [ -e "$s" ] || continue
    if [ -e "${s%.sha256}" ]; then out=$(sha256sum -c "$s" 2>&1); check "the Pi image's checksum" $? "$out"; fi
done
cd "$ROOT"

# ---- 3. attestations
files=$(cd "$ASSETS" && ls | grep -v -e '^SHA256SUMS$' -e '\.sha256$')
if gh_ok; then
    for f in $files; do
        out=$(gh attestation verify "$ASSETS/$f" -R "$REPO" 2>&1); check "attestation of $f (gh)" $? "$(echo "$out" | tail -2)"
    done
else
    out=$(cd "$ASSETS" && uv run -q --with sigstore python -I "$ROOT/tools/release/verify_attestation.py" "$REPO" "$TAG" $files 2>&1)
    rc=$?; echo "$out" | sed 's/^/  /'
    check "attestations of the release assets (sigstore)" $rc
fi

# ---- 4. the archive in a clean container
ARCHIVE="$ASSETS/hearth-$VERSION-linux-x86_64.tar.gz"
if [ -f "$ARCHIVE" ]; then
    out=$(HEARTH_ARCHIVE="$ARCHIVE" tools/test_install.sh x86_64 2>&1); rc=$?
    echo "$out" | grep -E '^(PASS|FAIL)' | sed 's/^/  /'
    check "the x86_64 archive installs, runs, updates and uninstalls (tools/test_install.sh)" $rc "$(echo "$out" | grep FAIL | head -3)"
else
    check "the x86_64 archive is there" 1
fi

# ---- 5. the Docker image
if docker pull -q "$IMAGE:$VERSION" > /dev/null 2>&1; then
    check "docker pull $IMAGE:$VERSION" 0
    # the bridge image of the same release, started against it (skipped when it can't be pulled)
    bridge=""
    docker pull -q "$IMAGE-bridge:$VERSION" > /dev/null 2>&1 && bridge="$IMAGE-bridge:$VERSION"
    check "docker pull $IMAGE-bridge:$VERSION" "$([ -n "$bridge" ]; echo $?)"
    out=$(tools/docker_smoke.sh "$IMAGE:$VERSION" $bridge 2>&1); rc=$?
    echo "$out" | grep -E '^(PASS|FAIL)' | sed 's/^/  /'
    check "the image starts, scans and serves the app; the bridge image connects (tools/docker_smoke.sh)" $rc "$(echo "$out" | grep FAIL | head -3)"
    digest=$(docker image inspect -f '{{range .RepoDigests}}{{println .}}{{end}}' "$IMAGE:$VERSION" | grep "^$IMAGE@" | head -1 | cut -d@ -f2)
    if gh_ok; then
        out=$(gh attestation verify "oci://$IMAGE:$VERSION" -R "$REPO" 2>&1); check "attestation of the image (gh)" $? "$(echo "$out" | tail -2)"
    elif [ -n "$digest" ]; then
        out=$(uv run -q --with sigstore python -I tools/release/verify_attestation.py "$REPO" "$TAG" --digest "$IMAGE:$VERSION" "$digest" 2>&1); rc=$?
        echo "$out" | sed 's/^/  /'
        check "attestation of the image (sigstore)" $rc
    else
        check "the image's digest" 1
    fi
else
    check "docker pull $IMAGE:$VERSION" 1 "not published or not public"
fi

echo
if [ "$fail" -eq 0 ]; then say "release $TAG: all checks passed"; else say "release $TAG: $fail check(s) failed"; fi
echo "{\"failures\": $fail}"
[ "$fail" -eq 0 ]
