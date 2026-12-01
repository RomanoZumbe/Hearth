#!/bin/sh
# The bridge image's entrypoint: runs hearth-bridge as the unprivileged `hearth` user with its
# state in /data. Run as root (the default), it first gives /data to that user (a bind-mounted
# ./bridge-data folder is created root-owned by Docker, and the bridge couldn't keep its id
# there) and adds it to the group of the sound devices passed in. Started with `user:`, it
# skips that and runs as that user.
set -e
DATA=/data
if [ "$(id -u)" = 0 ]; then
    mkdir -p "$DATA"
    find "$DATA" ! -user hearth -exec chown hearth:hearth {} + 2> /dev/null || true
    for dev in /dev/snd/*; do
        [ -e "$dev" ] || continue
        gid=$(stat -c %g "$dev")
        getent group "$gid" > /dev/null || groupadd --system --gid "$gid" "hostdev$gid"
        usermod -aG "$(getent group "$gid" | cut -d: -f1)" hearth
    done
    exec setpriv --reuid hearth --regid hearth --init-groups /usr/local/bin/hearth-bridge --state "$DATA/state.json" "$@"
fi
exec /usr/local/bin/hearth-bridge --state "$DATA/state.json" "$@"
