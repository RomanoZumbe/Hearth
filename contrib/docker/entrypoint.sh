#!/bin/sh
# Hearth's Docker entrypoint: prepares /data, puts the plugins that come with the image into
# /data/plugins (updating them, leaving plugins you added alone), then runs the server as the
# unprivileged `hearth` user. Run as root (the default), it first gives /data to that user, so
# a bind-mounted ./data folder works without chown on the host. Started with `user:`, it skips
# that and runs as that user.
set -e
DATA=${HEARTH_DATA:-/data}
PLUGINS=${HEARTH_PLUGINS:-$DATA/plugins}
THEMES=${HEARTH_THEMES_DIR:-$DATA/themes}

prepare() {
    mkdir -p "$DATA" "$PLUGINS" "$THEMES"
    # the image's plugins and themes, updated on every start; ones you added or made stay
    for p in /opt/hearth/plugins/*/; do
        [ -d "$p" ] || continue
        name=$(basename "$p")
        mkdir -p "$PLUGINS/$name"
        cp -r "$p". "$PLUGINS/$name/"
    done
    cp -r /opt/hearth/themes/. "$THEMES/"
}

if [ "$(id -u)" = 0 ]; then
    prepare
    # a fresh (root-owned) data folder becomes the hearth user's
    find "$DATA" ! -user hearth -exec chown hearth:hearth {} + 2> /dev/null || true
    # the sound devices' group, when /dev/snd is passed in with another gid than the image's
    for dev in /dev/snd/* /dev/sr*; do
        [ -e "$dev" ] || continue
        gid=$(stat -c %g "$dev")
        getent group "$gid" > /dev/null || groupadd --system --gid "$gid" "hostdev$gid"
        usermod -aG "$(getent group "$gid" | cut -d: -f1)" hearth
    done
    exec setpriv --reuid hearth --regid hearth --init-groups /opt/hearth/hearth "$@"
fi
prepare
exec /opt/hearth/hearth "$@"
