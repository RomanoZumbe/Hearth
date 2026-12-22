# Hearth in Docker (release plan, phase 3).
#
#   docker build -t hearth .                      # the server (default target)
#   docker build -t hearth-bridge --target bridge .
#   docker buildx build --platform linux/amd64,linux/arm64 -t ghcr.io/romanozumbe/hearth .
#
# The build stage runs on the build machine's platform and cross-compiles for the target
# (arm64 via gcc-aarch64-linux-gnu), which is much faster than compiling under emulation. Only
# the small runtime stages run on the target platform. See docs/install.md and
# docker-compose.yml.

ARG BUILDPLATFORM=linux/amd64
ARG RUST_VERSION=1.98.1

# ---------- build: the server, the bridge, the plugins' WASM backends ----------
FROM --platform=$BUILDPLATFORM debian:bookworm AS build
ARG TARGETARCH=amd64
ARG RUST_VERSION
# the version the binaries report (release plan, phase 1; docs/releases.md): HEARTH_RELEASE=1
# for a release (0.9.0), else HEARTH_BUILD is the build id (0.9.0-dev+<id>; the build context
# has no .git, so pass it: --build-arg HEARTH_BUILD=$(tools/build_id.sh))
ARG HEARTH_BUILD=
ARG HEARTH_RELEASE=
ENV HEARTH_BUILD=$HEARTH_BUILD HEARTH_RELEASE=$HEARTH_RELEASE
RUN dpkg --add-architecture arm64 \
 && apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates curl build-essential pkgconf libasound2-dev \
 && if [ "$TARGETARCH" = arm64 ]; then apt-get install -y --no-install-recommends gcc-aarch64-linux-gnu libc6-dev-arm64-cross libasound2-dev:arm64; fi \
 && rm -rf /var/lib/apt/lists/*
ENV RUSTUP_HOME=/opt/rustup CARGO_HOME=/opt/cargo PATH=/opt/cargo/bin:$PATH \
    CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc \
    CC_aarch64_unknown_linux_gnu=aarch64-linux-gnu-gcc \
    AR_aarch64_unknown_linux_gnu=aarch64-linux-gnu-ar
RUN curl -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain ${RUST_VERSION} \
      --target wasm32-unknown-unknown --target aarch64-unknown-linux-gnu
WORKDIR /src
COPY . .
RUN set -e; \
    case "$TARGETARCH" in \
      amd64) T=x86_64-unknown-linux-gnu; STRIP=strip ;; \
      arm64) T=aarch64-unknown-linux-gnu; STRIP=aarch64-linux-gnu-strip; \
             export PKG_CONFIG_ALLOW_CROSS=1 PKG_CONFIG_LIBDIR=/usr/lib/aarch64-linux-gnu/pkgconfig:/usr/share/pkgconfig ;; \
      *) echo "unsupported architecture $TARGETARCH"; exit 1 ;; \
    esac; \
    cargo build --release --locked --target "$T" -p hearth -p hearth-bridge; \
    mkdir -p /out/bin; \
    cp "target/$T/release/hearth" "target/$T/release/hearth-bridge" /out/bin/; \
    $STRIP /out/bin/hearth /out/bin/hearth-bridge
# plugins that come with Hearth: their WASM backends (Milkdrop has none)
RUN set -e; \
    for p in plugins/knob plugins/roomcorrection plugins/mcp plugins/mixes; do \
      name=$(sed -n 's/^name = "\(.*\)"/\1/p' "$p/Cargo.toml" | head -1); \
      cargo build --release --target wasm32-unknown-unknown --manifest-path "$p/Cargo.toml" --target-dir /src/target/wasm; \
      cp "target/wasm/wasm32-unknown-unknown/release/$(echo "$name" | tr - _).wasm" "$p/plugin.wasm"; \
    done; \
    mkdir -p /out/share; \
    cp -r web themes /out/share/; \
    mkdir -p /out/share/plugins; \
    for p in milkdrop knob roomcorrection mcp mixes parallax; do \
      mkdir -p "/out/share/plugins/$p"; \
      cp plugins/$p/plugin.toml "/out/share/plugins/$p/"; \
      for f in web plugin.wasm migrations README.md; do [ -e "plugins/$p/$f" ] && cp -r "plugins/$p/$f" "/out/share/plugins/$p/"; done; \
    done; \
    cp hearth.example.toml LICENSE /out/share/

# ---------- runtime: what both images share ----------
FROM debian:bookworm-slim AS runtime
RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates curl libasound2 pulseaudio-utils pipewire-bin \
 && rm -rf /var/lib/apt/lists/* \
 && groupadd --system --gid 1000 hearth \
 && useradd --system --uid 1000 --gid hearth --groups audio --home-dir /data --no-create-home hearth

# ---------- the bridge: this machine's sound cards as Hearth speakers ----------
FROM runtime AS bridge
COPY --from=build /out/bin/hearth-bridge /usr/local/bin/hearth-bridge
COPY contrib/docker/bridge-entrypoint.sh /usr/local/bin/bridge-entrypoint.sh
ENV HOME=/data
# owned by hearth, so a fresh volume is writable; the entrypoint fixes bind-mounted folders
RUN mkdir -p /data && chown hearth:hearth /data
VOLUME /data
# --server is optional (found by broadcast on the host network); add --name, --device, …
# Starts as root only to hand /data and the sound devices to the hearth user, then runs as it.
ENTRYPOINT ["/usr/local/bin/bridge-entrypoint.sh"]

# ---------- the server (default) ----------
FROM runtime AS server
# AcoustID fingerprints, CD ripping (cd-info, cd-paranoia), ejecting; Kerberos for FreeIPA's
# single sign-on (loaded only when a keytab is configured)
RUN apt-get update \
 && apt-get install -y --no-install-recommends libchromaprint-tools libcdio-utils cd-paranoia eject libgssapi-krb5-2 \
 && rm -rf /var/lib/apt/lists/* \
 && usermod -aG cdrom hearth
WORKDIR /opt/hearth
COPY --from=build /out/share/ /opt/hearth/
COPY --from=build /out/bin/hearth /opt/hearth/hearth
COPY contrib/docker/entrypoint.sh /opt/hearth/entrypoint.sh
ENV HEARTH_DATA=/data \
    HEARTH_MUSIC=/music \
    HEARTH_BROWSE_ROOTS=/music \
    HEARTH_PLUGINS=/data/plugins \
    HEARTH_THEMES_DIR=/data/themes \
    HEARTH_APP_DIR=/data/app \
    HEARTH_BRIDGE_BUILDS=/data/bridge-builds \
    HEARTH_INSTALL_TYPE=docker
VOLUME /data
EXPOSE 9330 9443
HEALTHCHECK --interval=30s --timeout=5s --start-period=20s \
  CMD curl -fsS "http://127.0.0.1:${HEARTH_PORT:-9330}/api/status" > /dev/null || exit 1
ENTRYPOINT ["/opt/hearth/entrypoint.sh"]
