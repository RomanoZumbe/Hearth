#!/bin/sh
# Build a release archive of Hearth for Linux (release plan, phase 4):
#   tools/build_release.sh x86_64        target/release-dist/hearth-<version>-linux-x86_64.tar.gz
#   tools/build_release.sh aarch64       ... for Raspberry Pi 3/4/5 (64-bit) and other arm64 boards
#   HEARTH_RELEASE=1 tools/build_release.sh x86_64    a release build (plain version; CI on a tag)
# and updates target/release-dist/SHA256SUMS.
#
# The binaries are built in a Debian 12 container (tools/release/Dockerfile), so they run on any
# Linux with glibc 2.34 or newer; the plugin backends in the WASM container
# (tools/build_wasm_plugins.sh). Runs as your user; crates come from ~/.cargo/registry.
# The archive: hearth, hearth-bridge, web/, themes/, plugins/ (built), hearth.example.toml,
# systemd/ units, hearth-server (the start script), install.sh, uninstall.sh, README.txt, LICENSE,
# CHANGELOG.md.
# Needs: Docker.
set -e
cd "$(dirname "$0")/.."
ARCH=${1:-}
case "$ARCH" in
    x86_64) TARGET=x86_64-unknown-linux-gnu; STRIP=strip; PKGDIR=/usr/lib/x86_64-linux-gnu/pkgconfig ;;
    aarch64) TARGET=aarch64-unknown-linux-gnu; STRIP=aarch64-linux-gnu-strip; PKGDIR=/usr/lib/aarch64-linux-gnu/pkgconfig ;;
    *) echo "usage: tools/build_release.sh x86_64|aarch64" >&2; exit 2 ;;
esac
IMAGE=hearth-release-build
docker build -q -t "$IMAGE" tools/release > /dev/null
REG="${CARGO_HOME:-$HOME/.cargo}/registry"
BUILD=$(tools/build_id.sh)
VERSION=$(HEARTH_BUILD="$BUILD" tools/version.sh)
NAME="hearth-$VERSION-linux-$ARCH"
mkdir -p "$REG" target/release-build/cargo target/release-dist

echo "building $NAME"
docker run --rm -u "$(id -u):$(id -g)" \
    -v "$PWD":/src -w /src \
    -v "$REG":/src/target/release-build/cargo/registry \
    -e CARGO_HOME=/src/target/release-build/cargo \
    -e HEARTH_BUILD="$BUILD" -e HEARTH_RELEASE="${HEARTH_RELEASE:-}" \
    -e PKG_CONFIG_LIBDIR="$PKGDIR:/usr/share/pkgconfig" \
    "$IMAGE" \
    cargo build --release --locked --target "$TARGET" --target-dir target/release-build -p hearth -p hearth-bridge

# the plugins that come with Hearth: backends built for WASM
for p in plugins/*/; do
    if [ -f "$p/Cargo.toml" ]; then tools/build_wasm_plugins.sh "${p%/}" > /dev/null; fi
done

STAGE="target/release-dist/$NAME"
if [ -e "$STAGE" ]; then mv "$STAGE" "target/release-dist/.old-$NAME-$(date +%s)"; fi
mkdir -p "$STAGE/systemd" "$STAGE/plugins"
out="target/release-build/$TARGET/release"
cp "$out/hearth" "$out/hearth-bridge" "$STAGE/"
docker run --rm -u "$(id -u):$(id -g)" -v "$PWD":/src -w /src "$IMAGE" $STRIP "$STAGE/hearth" "$STAGE/hearth-bridge"
cp -r web "$STAGE/"
# the themes that come with Hearth (not ones made in the app here: custom-*)
mkdir -p "$STAGE/themes"
for t in themes/*; do
    case "$(basename "$t")" in custom-*) continue ;; esac
    cp -r "$t" "$STAGE/themes/"
done
# each plugin: what Hearth loads (manifest, built backend, web part, migrations, readme, licences);
# not its source code
for p in plugins/*/; do
    p=${p%/}; n=$(basename "$p"); d="$STAGE/plugins/$n"
    [ -f "$p/plugin.toml" ] || continue
    if [ -f "$p/Cargo.toml" ] && [ ! -f "$p/plugin.wasm" ]; then echo "$p: plugin.wasm missing" >&2; exit 1; fi
    mkdir -p "$d"
    for f in plugin.toml plugin.wasm README.md LICENSE; do if [ -f "$p/$f" ]; then cp "$p/$f" "$d/"; fi; done
    for sub in web migrations; do if [ -d "$p/$sub" ]; then cp -r "$p/$sub" "$d/"; fi; done
done
cp hearth.example.toml LICENSE CHANGELOG.md "$STAGE/"
cp contrib/install/hearth.service contrib/install/hearth-bridge.service "$STAGE/systemd/"
cp contrib/install/install.sh contrib/install/uninstall.sh contrib/install/hearth-server "$STAGE/"
sed "s/@VERSION@/$VERSION/g; s/@ARCH@/$ARCH/g" contrib/install/README.txt > "$STAGE/README.txt"
echo "$VERSION" > "$STAGE/VERSION"
chmod +x "$STAGE/install.sh" "$STAGE/uninstall.sh" "$STAGE/hearth-server"

tar -C target/release-dist -czf "target/release-dist/$NAME.tar.gz" "$NAME"
(cd target/release-dist && sha256sum hearth-*.tar.gz > SHA256SUMS)
echo "target/release-dist/$NAME.tar.gz ($(du -h "target/release-dist/$NAME.tar.gz" | cut -f1))"
