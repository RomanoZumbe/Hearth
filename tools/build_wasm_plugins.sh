#!/bin/sh
# Build plugin backends (WASM): the example plugins and the test plugins, or the crates given as
# arguments (folders with a Cargo.toml and a plugin.toml). Each one's plugin.wasm lands next to
# its plugin.toml, ready to copy into Hearth's plugins folder or zip and upload.
#
# Compiles in a container with Rust's wasm32 target (tools/wasm/Dockerfile), as your user;
# crates come from your ~/.cargo/registry (downloaded there if missing). Needs: Docker.
set -e
cd "$(dirname "$0")/.."
IMAGE=hearth-wasm-build
docker build -q -t "$IMAGE" tools/wasm > /dev/null
REG="${CARGO_HOME:-$HOME/.cargo}/registry"
mkdir -p "$REG" target/wasm/cargo
CRATES=${*:-"examples/plugins/listenbrainz examples/plugins/ratings tests/plugins/wasmtest tests/plugins/hooktest"}
for crate in $CRATES; do
    name=$(sed -n 's/^name = "\(.*\)"/\1/p' "$crate/Cargo.toml" | head -1)
    docker run --rm -u "$(id -u):$(id -g)" \
        -v "$PWD":/src -w "/src/$crate" \
        -v "$REG":/src/target/wasm/cargo/registry \
        -e CARGO_HOME=/src/target/wasm/cargo \
        "$IMAGE" \
        cargo build --release --target wasm32-unknown-unknown --target-dir /src/target/wasm
    cp "target/wasm/wasm32-unknown-unknown/release/$(echo "$name" | tr - _).wasm" "$crate/plugin.wasm"
    echo "$crate/plugin.wasm: $(wc -c < "$crate/plugin.wasm") bytes"
done
