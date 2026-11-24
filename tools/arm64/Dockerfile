# Cross-compiler for Hearth on Raspberry Pi (arm64): Debian of the same release as the Pi image
# (Raspberry Pi OS is based on Debian trixie), so the binaries match the image's glibc.
# Used by tools/build_arm64.sh; nothing here runs on the Pi.
FROM debian:trixie

ARG RUST_VERSION=1.98.1
RUN dpkg --add-architecture arm64 \
 && apt-get update \
 && apt-get install -y --no-install-recommends \
      ca-certificates curl build-essential pkgconf \
      gcc-aarch64-linux-gnu libc6-dev-arm64-cross \
      libasound2-dev:arm64 mtools \
 && rm -rf /var/lib/apt/lists/*

ENV RUSTUP_HOME=/opt/rustup CARGO_HOME=/opt/cargo PATH=/opt/cargo/bin:$PATH
RUN curl -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain ${RUST_VERSION} \
      --target aarch64-unknown-linux-gnu \
 && chmod -R a+rX /opt/rustup /opt/cargo

# Linker and C compiler for the Pi (ring, bundled SQLite), ALSA's arm64 pkg-config files.
ENV CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc \
    CC_aarch64_unknown_linux_gnu=aarch64-linux-gnu-gcc \
    AR_aarch64_unknown_linux_gnu=aarch64-linux-gnu-ar \
    PKG_CONFIG_ALLOW_CROSS=1 \
    PKG_CONFIG_LIBDIR=/usr/lib/aarch64-linux-gnu/pkgconfig:/usr/share/pkgconfig
