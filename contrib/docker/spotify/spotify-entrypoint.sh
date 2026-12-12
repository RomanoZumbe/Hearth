#!/bin/sh
# Entrypoint of the self-built Spotify image (contrib/docker/spotify): starts a PulseAudio daemon
# for the Spotify devices' null sinks (no sound card: only its socket, anonymous access, never
# exits on idle) as the user Hearth runs as, then Hearth's own entrypoint. The daemon's home is
# the runtime folder: /data may still belong to root until Hearth's entrypoint hands it over.
set -e
RUN_DIR=${XDG_RUNTIME_DIR:-/tmp/hearth-run}
export XDG_RUNTIME_DIR="$RUN_DIR"
mkdir -p "$RUN_DIR"
chmod 0700 "$RUN_DIR"
PULSE="pulseaudio --daemonize=yes --exit-idle-time=-1 --disallow-exit=yes --log-target=stderr -n"
LOAD="module-native-protocol-unix auth-anonymous=1"
if [ "$(id -u)" = 0 ]; then
    # Hearth's entrypoint switches to the hearth user: the daemon must be that user's too
    chown hearth:hearth "$RUN_DIR"
    setpriv --reuid hearth --regid hearth --init-groups env HOME="$RUN_DIR" $PULSE --load="$LOAD" \
        || echo "spotify-entrypoint: PulseAudio didn't start; Spotify devices will have no sound" >&2
else
    HOME="$RUN_DIR" $PULSE --load="$LOAD" \
        || echo "spotify-entrypoint: PulseAudio didn't start; Spotify devices will have no sound" >&2
fi
export HOME=/data
exec /opt/hearth/entrypoint.sh "$@"
