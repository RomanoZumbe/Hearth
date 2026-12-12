# Hearth with Spotify devices ("Hearth – Kitchen" in the Spotify app), built by you.
#
# Spotify's Web Playback SDK plays DRM-protected streams, so the browser needs Google's Widevine
# module. Widevine and Google Chrome are proprietary: Hearth's public image must not contain
# them, and Debian's Chromium doesn't have Widevine. This file adds them on your machine, so
# Google Chrome is downloaded by you from Google, under Google's terms
# (https://www.google.com/chrome/terms/). It also adds a PulseAudio daemon for the devices'
# virtual sinks. linux/amd64 only: Google has no Chrome for Linux on arm64.
#
#   docker build -t hearth-spotify contrib/docker/spotify
#   docker build -t hearth-spotify --build-arg BASE=ghcr.io/romanozumbe/hearth:0.9.0 contrib/docker/spotify
#
# Then use `image: hearth-spotify` in docker-compose.yml. Rebuild it after updating Hearth's
# image (and now and then for Chrome's security updates). Docs: docs/install.md, "Spotify devices".
ARG BASE=ghcr.io/romanozumbe/hearth:latest
FROM ${BASE}
USER root
RUN [ "$(dpkg --print-architecture)" = amd64 ] \
      || { echo "Google Chrome exists for linux/amd64 only (see docs/install.md)" >&2; exit 1; } \
 && apt-get update \
 && apt-get install -y --no-install-recommends wget ca-certificates pulseaudio \
 && wget -q -O /tmp/chrome.deb https://dl.google.com/linux/direct/google-chrome-stable_current_amd64.deb \
 && apt-get install -y --no-install-recommends /tmp/chrome.deb \
 && rm -rf /tmp/chrome.deb /var/lib/apt/lists/* \
 && test -f /opt/google/chrome/WidevineCdm/_platform_specific/linux_x64/libwidevinecdm.so
COPY spotify-entrypoint.sh /opt/hearth/spotify-entrypoint.sh
RUN chmod 0755 /opt/hearth/spotify-entrypoint.sh
# Chrome in a container: no user namespaces for its sandbox, and a small /dev/shm. The browser
# only opens Hearth's own player page (which loads Spotify's SDK).
ENV HEARTH_SPOTIFY_AUDIO=pulse \
    HEARTH_SPOTIFY_BROWSER="google-chrome --headless=new --no-sandbox --disable-dev-shm-usage --disable-gpu --no-first-run --no-default-browser-check --disable-background-networking --autoplay-policy=no-user-gesture-required --user-data-dir={profile} {url}" \
    XDG_RUNTIME_DIR=/tmp/hearth-run
ENTRYPOINT ["/opt/hearth/spotify-entrypoint.sh"]
