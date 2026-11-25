# Headless Chromium for the layout checks (tests/ui/shots.mjs): real layout at real screen
# sizes, driven over the DevTools protocol. Build: docker build -t hearth-shot tools/ui-shot
FROM debian:trixie
RUN apt-get update && apt-get install -y --no-install-recommends chromium fonts-noto-core fonts-noto-color-emoji \
    && rm -rf /var/lib/apt/lists/*
