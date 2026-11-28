# Rust with the wasm32 target, for plugin backends (tools/build_wasm_plugins.sh). Nothing in
# here runs in Hearth: it only compiles the plugins' .wasm modules.
FROM debian:trixie

ARG RUST_VERSION=1.98.1
RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates curl build-essential \
 && rm -rf /var/lib/apt/lists/*

ENV RUSTUP_HOME=/opt/rustup CARGO_HOME=/opt/cargo PATH=/opt/cargo/bin:$PATH
RUN curl -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain ${RUST_VERSION} \
      --target wasm32-unknown-unknown \
 && chmod -R a+rX /opt/rustup /opt/cargo
