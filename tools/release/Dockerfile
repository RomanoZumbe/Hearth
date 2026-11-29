# Builds Hearth's release archives (tools/build_release.sh) for x86-64 and arm64 on Debian 12
# (bookworm): the binaries need glibc 2.34 or newer, so they run on Raspberry Pi OS, Debian 12+
# and Ubuntu 22.04+. Rust from rustup (its standard library targets the baseline CPU of each
# architecture). Nothing in here ends up in the archives except the compiled binaries.
FROM debian:bookworm

ARG RUST_VERSION=1.98.1
RUN dpkg --add-architecture arm64 \
 && apt-get update \
 && apt-get install -y --no-install-recommends \
      ca-certificates curl build-essential pkgconf git \
      libasound2-dev \
      gcc-aarch64-linux-gnu libc6-dev-arm64-cross libasound2-dev:arm64 \
      binutils-aarch64-linux-gnu \
 && rm -rf /var/lib/apt/lists/*

ENV RUSTUP_HOME=/opt/rustup CARGO_HOME=/opt/cargo PATH=/opt/cargo/bin:$PATH
RUN curl -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain ${RUST_VERSION} \
      --target x86_64-unknown-linux-gnu --target aarch64-unknown-linux-gnu \
 && chmod -R a+rX /opt/rustup /opt/cargo

# arm64: the cross linker and C compiler (ring, bundled SQLite) and ALSA's arm64 pkg-config files.
ENV CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc \
    CC_aarch64_unknown_linux_gnu=aarch64-linux-gnu-gcc \
    AR_aarch64_unknown_linux_gnu=aarch64-linux-gnu-ar \
    PKG_CONFIG_ALLOW_CROSS=1
