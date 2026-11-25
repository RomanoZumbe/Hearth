#!/bin/sh
# Build hearth and hearth-bridge for Raspberry Pi 3/4/5 (64-bit): target/arm64/dist/.
#
# Cross-compiles in a Debian trixie container (tools/arm64/Dockerfile), the release Raspberry
# Pi OS is based on, so the binaries need the same glibc as the Pi image. Runs as your user;
# crates come from your ~/.cargo/registry (downloaded there if missing).
# Needs: Docker usable by your user.
set -e
cd "$(dirname "$0")/.."
IMAGE=hearth-arm64-build
docker build -q -t "$IMAGE" tools/arm64 > /dev/null
REG="${CARGO_HOME:-$HOME/.cargo}/registry"
BUILD=$(tools/build_id.sh)
mkdir -p "$REG" target/arm64/cargo
docker run --rm -u "$(id -u):$(id -g)" \
    -v "$PWD":/src -w /src \
    -v "$REG":/src/target/arm64/cargo/registry \
    -e CARGO_HOME=/src/target/arm64/cargo \
    -e HEARTH_BUILD="$BUILD" \
    "$IMAGE" \
    cargo build --release --locked --target aarch64-unknown-linux-gnu --target-dir target/arm64 -p hearth -p hearth-bridge
out=target/arm64/aarch64-unknown-linux-gnu/release
mkdir -p target/arm64/dist
cp "$out/hearth" "$out/hearth-bridge" target/arm64/dist/
# the version the bridge reports, for offering it as an update (tools/publish_bridge.sh)
echo "$(sed -n 's/^version = "\(.*\)"/\1/p' crates/hearth-bridge/Cargo.toml | head -1)+$BUILD" > target/arm64/dist/hearth-bridge.version
# no debug symbols on the Pi (the server shrinks from ~24 MB to ~13 MB)
docker run --rm -u "$(id -u):$(id -g)" -v "$PWD":/src -w /src "$IMAGE" aarch64-linux-gnu-strip target/arm64/dist/hearth target/arm64/dist/hearth-bridge
# The Pi's libraries from the container, and launchers that run the binaries here under
# qemu-user (for tests): target/arm64/qemu/hearth-bridge ...
mkdir -p target/arm64/sysroot target/arm64/qemu
docker run --rm "$IMAGE" tar -C / -c usr/aarch64-linux-gnu/lib usr/lib/aarch64-linux-gnu | tar -x -C target/arm64/sysroot
[ -e target/arm64/sysroot/lib ] || ln -s usr/aarch64-linux-gnu/lib target/arm64/sysroot/lib
for b in hearth hearth-bridge; do
    printf '#!/bin/sh\nd=$(cd "$(dirname "$0")/.." && pwd)\nexec qemu-aarch64 -L "$d/sysroot" "$d/dist/%s" "$@"\n' "$b" > "target/arm64/qemu/$b"
    chmod +x "target/arm64/qemu/$b"
done
file target/arm64/dist/hearth target/arm64/dist/hearth-bridge
