#!/bin/sh
# Build hearth-bridge for other x86-64 Linux machines: target/portable/dist/hearth-bridge.
#
# A normal build on this (Gentoo) machine inherits its CPU level: Gentoo's Rust standard
# library is compiled with -C target-cpu=native (AVX-512 code in std), and glibc's crt1.o
# carries an "x86-64-v4 needed" marker, so such binaries refuse to start elsewhere ("CPU ISA
# level is lower than required"). Here std is rebuilt from rust-src for the baseline x86-64,
# and the bogus marker (crt1.o itself uses only baseline instructions) is removed.
# The result still needs glibc 2.39 or newer on the other machine.
set -e
cd "$(dirname "$0")/.."
BUILD=$(tools/build_id.sh)
HEARTH_BUILD="$BUILD" RUSTC_BOOTSTRAP=1 RUSTFLAGS="-C target-cpu=x86-64" cargo build --release -p hearth-bridge \
    -Z build-std=std,panic_abort --target x86_64-unknown-linux-gnu --target-dir target/portable
out=target/portable/x86_64-unknown-linux-gnu/release/hearth-bridge
if objdump -d --no-show-raw-insn "$out" | grep -q '%zmm'; then
    echo "AVX-512 instructions found; not a portable build" >&2
    exit 1
fi
mkdir -p target/portable/dist
objcopy --remove-section=.note.gnu.property "$out" target/portable/dist/hearth-bridge
echo "$(sed -n 's/^version = "\(.*\)"/\1/p' crates/hearth-bridge/Cargo.toml | head -1)+$BUILD" > target/portable/dist/hearth-bridge.version
echo "target/portable/dist/hearth-bridge"
