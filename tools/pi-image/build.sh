#!/bin/sh
# Build the Hearth image for Raspberry Pi 3/4/5 (64-bit): target/pi-image/hearth-pi-*.img.xz
#
# Raspberry Pi OS Lite (trixie, arm64) from pi-gen's arm64 branch, plus stage-hearth: the
# Hearth binaries (tools/build_arm64.sh), first-boot setup from hearth.txt, the bridge and
# kiosk services, a read-only system with a /data partition.
#
# pi-gen builds in a privileged Docker container (it needs loop devices and chroots).
# Needs: Docker usable by your user, about 15 GB free, network access.
# After a failed run: CONTINUE=1 tools/pi-image/build.sh reuses the stopped build container.
set -e
cd "$(dirname "$0")/../.."
ROOT=$(pwd)
PG=target/pi-image/pi-gen
# HEARTH_PI_BINARIES=<dir>: use hearth and hearth-bridge (arm64) from there, e.g. a release
# archive CI built already; otherwise build them (tools/build_arm64.sh)
BIN=${HEARTH_PI_BINARIES:-target/arm64/dist}
[ -n "$HEARTH_PI_BINARIES" ] || tools/build_arm64.sh
[ -d "$PG" ] || git clone --depth 1 --branch arm64 https://github.com/RPI-Distro/pi-gen.git "$PG"

# our stage and settings inside the pi-gen tree (build-docker.sh copies only that tree)
mkdir -p "$PG/stage-hearth"
cp -a tools/pi-image/stage-hearth/. "$PG/stage-hearth/"
F="$PG/stage-hearth/01-hearth/files"
mkdir -p "$F/bin"
cp "$BIN/hearth" "$BIN/hearth-bridge" "$F/bin/"
# the web app and the bundled themes for the server role (only files in git: no own themes)
mkdir -p "$F/share"
git ls-files -z web themes | xargs -0 cp --parents -t "$F/share/"
# the version as the binaries report it: plain for a release (HEARTH_RELEASE=1), else -dev+<build>
VERSION="$(tools/version.sh)"
echo "$VERSION" > "$F/VERSION"
chmod +x "$PG/stage-hearth/prerun.sh" "$PG"/stage-hearth/*/*.sh
cp tools/pi-image/config "$PG/config"
echo "FIRST_USER_PASS=\"$(head -c 18 /dev/urandom | base64 | tr -d '/+=')\"" >> "$PG/config"
# only our image: no Lite export from stage2
touch "$PG/stage2/SKIP_IMAGES"

cd "$PG"
# The host's live /dev: a privileged container's /dev is filled once at its start, so loop
# devices created later (for the image file) would be missing ("losetup … (lost)").
# CONTINUE=1 picks up a stopped build (pi-gen keeps the finished stages).
GIT_HASH=$(git rev-parse HEAD) PIGEN_DOCKER_OPTS="-v /dev:/dev ${PIGEN_DOCKER_OPTS:-}" ./build-docker.sh
cd "$ROOT"
img=$(ls -t "$PG"/deploy/*.img.xz | head -1)
out="target/pi-image/hearth-pi-${VERSION}-arm64.img.xz"
cp "$img" "$out"
echo "$out"
