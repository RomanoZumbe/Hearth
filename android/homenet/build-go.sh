#!/bin/sh
# Builds the WireGuard netstack library (go/) into an AAR with gomobile.
# Usage: build-go.sh <out.aar>
# Needs: Go (>= 1.24), the Android SDK (ANDROID_HOME or ~/Android/Sdk) with an NDK
# (`sdkmanager "ndk;29.0.14206865"`). gomobile/gobind are installed into the build folder at the
# version pinned in go/go.mod.
set -eu
out=$(realpath -m "$1")
here=$(cd "$(dirname "$0")" && pwd)
sdk=${ANDROID_HOME:-${ANDROID_SDK_ROOT:-$HOME/Android/Sdk}}
if [ -z "${ANDROID_NDK_HOME:-}" ]; then
    ANDROID_NDK_HOME=$(ls -d "$sdk"/ndk/* 2>/dev/null | sort -V | tail -1)
fi
if [ -z "$ANDROID_NDK_HOME" ] || [ ! -d "$ANDROID_NDK_HOME" ]; then
    echo "homenet: no Android NDK found. Install one: sdkmanager \"ndk;29.0.14206865\"" >&2
    exit 1
fi
command -v go >/dev/null || { echo "homenet: Go is not installed" >&2; exit 1; }
export ANDROID_HOME="$sdk" ANDROID_NDK_HOME
tools="$(dirname "$out")/gotools"
mkdir -p "$tools"
cd "$here/go"
mobile=$(go list -m -f '{{.Version}}' golang.org/x/mobile)
if [ ! -x "$tools/gomobile" ] || [ "$(cat "$tools/version" 2>/dev/null)" != "$mobile" ]; then
    GOBIN="$tools" GOFLAGS=-mod=mod go install "golang.org/x/mobile/cmd/gomobile@$mobile" "golang.org/x/mobile/cmd/gobind@$mobile"
    echo "$mobile" > "$tools/version"
fi
export PATH="$tools:$PATH"
# arm64 for phones, x86_64 for the emulator. -trimpath + no DWARF: smaller, reproducible.
GOFLAGS=-mod=mod gomobile bind -target=android/arm64,android/amd64 -androidapi 26 \
    -javapkg de.romanozumbe.homenet -trimpath -ldflags="-s -w -buildid=" -o "$out" .
rm -f "${out%.aar}-sources.jar"
