#!/bin/bash -e
# Chromium: called "chromium" on current Raspberry Pi OS, "chromium-browser" on older ones.
apt-get install -y --no-install-recommends chromium || apt-get install -y --no-install-recommends chromium-browser
command -v chromium > /dev/null || ln -s "$(command -v chromium-browser)" /usr/local/bin/chromium
