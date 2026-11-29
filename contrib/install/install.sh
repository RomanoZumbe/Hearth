#!/bin/sh
# Install (or update) Hearth from this release archive as a system service.
#
#   sudo ./install.sh --server [--music /path/to/music ...] [--port 9330]
#   sudo ./install.sh --bridge [--bridge-args "--server host --name Kitchen"]
#   sudo ./install.sh --server --no-start      install only (containers, images)
#
# Puts the program in /opt/hearth and keeps your data in /var/lib/hearth (database, settings,
# themes you made, plugin data, certificates); your settings (music folders, port) go into
# /etc/default/hearth. Running it again from a newer archive updates the
# program and keeps the data. Without --server or --bridge it asks.
#
# On a machine without systemd (a container), it installs everything and says how to start
# Hearth by hand.
set -e
HERE=$(cd "$(dirname "$0")" && pwd)
PREFIX=/opt/hearth
DATA=/var/lib/hearth
ROLE=""
MUSIC=""
PORT=9330
BRIDGE_ARGS=""
START=yes

while [ $# -gt 0 ]; do
    case "$1" in
        --server) ROLE=server ;;
        --bridge) ROLE=bridge ;;
        --music) shift; MUSIC="$MUSIC
$1" ;;
        --port) shift; PORT=$1 ;;
        --bridge-args) shift; BRIDGE_ARGS=$1 ;;
        --no-start) START=no ;;
        -h|--help) sed -n '2,13p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
        *) echo "install.sh: unknown option $1 (see --help)" >&2; exit 2 ;;
    esac
    shift
done

[ "$(id -u)" = 0 ] || { echo "install.sh: run it as root (sudo ./install.sh …)" >&2; exit 1; }
[ -x "$HERE/hearth" ] && [ -x "$HERE/hearth-bridge" ] || { echo "install.sh: run it from the unpacked release archive" >&2; exit 1; }
VERSION=$(cat "$HERE/VERSION" 2>/dev/null || echo "?")

if [ -z "$ROLE" ]; then
    printf 'Install Hearth %s as (1) the server or (2) a bridge (this machine as a speaker for a server)? [1] ' "$VERSION"
    read -r answer || answer=1
    case "$answer" in 2|b|bridge) ROLE=bridge ;; *) ROLE=server ;; esac
fi

# the user the service runs as, with access to sound cards, CD drives and USB serial devices
if ! id hearth > /dev/null 2>&1; then
    if command -v useradd > /dev/null; then
        useradd --system --home-dir "$DATA" --no-create-home --shell /usr/sbin/nologin hearth
    else
        adduser -S -H -h "$DATA" -s /sbin/nologin hearth  # busybox
    fi
fi
for g in audio cdrom dialout; do
    if getent group "$g" > /dev/null 2>&1; then
        if command -v usermod > /dev/null; then usermod -aG "$g" hearth; else addgroup hearth "$g" 2> /dev/null || true; fi
    fi
done

# the program: replaced as a whole (the data folder is separate)
mkdir -p "$PREFIX"
for d in web themes plugins; do
    if [ -d "$PREFIX/$d" ]; then rm -rf "${PREFIX:?}/$d"; fi
done
cp "$HERE/hearth" "$HERE/hearth-bridge" "$HERE/hearth-server" "$PREFIX/"
cp -r "$HERE/web" "$HERE/themes" "$HERE/plugins" "$PREFIX/"
cp "$HERE/hearth.example.toml" "$HERE/VERSION" "$HERE/README.txt" "$PREFIX/"
if [ -f "$HERE/CHANGELOG.md" ]; then cp "$HERE/CHANGELOG.md" "$PREFIX/"; fi
cp "$HERE/uninstall.sh" "$PREFIX/"
chmod 755 "$PREFIX/hearth" "$PREFIX/hearth-bridge" "$PREFIX/hearth-server" "$PREFIX/uninstall.sh"

# libraries the programs need (ALSA for sound cards): installed with apt when it's there
missing=""
if command -v ldd > /dev/null; then
    missing=$(ldd "$PREFIX/hearth" "$PREFIX/hearth-bridge" 2> /dev/null | awk '/not found/{print $1}' | sort -u)
fi
if [ -n "$missing" ]; then
    pkgs=""
    for lib in $missing; do
        case "$lib" in
            libasound.so.*) pkgs="$pkgs libasound2" ;;
            *) pkgs="$pkgs ?$lib" ;;
        esac
    done
    if command -v apt-get > /dev/null && ! echo "$pkgs" | grep -q '?'; then
        echo "installing what Hearth needs:$pkgs"
        DEBIAN_FRONTEND=noninteractive apt-get update -qq > /dev/null 2>&1 || true
        # shellcheck disable=SC2086
        DEBIAN_FRONTEND=noninteractive apt-get install -y -qq --no-install-recommends $pkgs > /dev/null
    else
        echo "install.sh: Hearth needs these libraries:$(echo $missing | sed 's/^/ /') (on Debian/Ubuntu: apt install libasound2)" >&2
        exit 1
    fi
fi

# the data folder: themes and plugins that come with Hearth are refreshed; ones you made or
# uploaded (custom-* themes, other plugin folders) and all data stay
mkdir -p "$DATA/themes" "$DATA/plugins" "$DATA/bridge-builds"
for t in "$PREFIX"/themes/*; do
    n=$(basename "$t")
    if [ -e "$DATA/themes/$n" ]; then rm -rf "${DATA:?}/themes/$n"; fi
    cp -r "$t" "$DATA/themes/"
done
for p in "$PREFIX"/plugins/*; do
    n=$(basename "$p")
    if [ -e "$DATA/plugins/$n" ]; then rm -rf "${DATA:?}/plugins/$n"; fi
    cp -r "$p" "$DATA/plugins/"
done

# your settings: /etc/default/hearth (HEARTH_* variables, read by hearth-server), written once
# and never overwritten. No config file is needed: music folders can also be added in the web
# app's setup and Settings → Library. (An older install's /var/lib/hearth/hearth.toml still works.)
if [ "$ROLE" = server ] && [ ! -f /etc/default/hearth ]; then
    music=""
    old_ifs=$IFS; IFS='
'
    for m in $MUSIC; do
        if [ -n "$m" ]; then music="$music${music:+:}$m"; fi
    done
    IFS=$old_ifs
    {
        echo "# Hearth's settings (HEARTH_* variables; every key of $PREFIX/hearth.example.toml works as"
        echo "# HEARTH_<KEY>). Written by install.sh, kept on updates. Restart after changes:"
        echo "#   sudo systemctl restart hearth"
        if [ -n "$music" ]; then echo "HEARTH_MUSIC=\"$music\""; else echo "#HEARTH_MUSIC=\"/path/to/music:/another/folder\""; fi
        if [ "$PORT" != 9330 ]; then echo "HEARTH_PORT=$PORT"; else echo "#HEARTH_PORT=9330"; fi
    } > /etc/default/hearth
fi
chown -R hearth:hearth "$DATA"

# the service
HAVE_SYSTEMD=no
if [ -d /run/systemd/system ] && command -v systemctl > /dev/null; then HAVE_SYSTEMD=yes; fi
UNIT=hearth
if [ "$ROLE" = bridge ]; then UNIT=hearth-bridge; fi
if [ "$ROLE" = bridge ] && [ -n "$BRIDGE_ARGS" ]; then
    echo "HEARTH_BRIDGE_ARGS=\"$BRIDGE_ARGS\"" > /etc/default/hearth-bridge
fi
if [ -d /etc/systemd/system ] || [ "$HAVE_SYSTEMD" = yes ]; then
    mkdir -p /etc/systemd/system
    cp "$HERE/systemd/$UNIT.service" /etc/systemd/system/
fi
if [ "$HAVE_SYSTEMD" = yes ]; then
    systemctl daemon-reload
    if [ "$START" = yes ]; then
        systemctl enable "$UNIT" > /dev/null 2>&1
        systemctl restart "$UNIT"
    fi
fi

echo "Hearth $VERSION installed: $PREFIX (program), $DATA (your data)."
if [ "$ROLE" = server ]; then
    ip=$(hostname -I 2>/dev/null | awk '{print $1}')
    [ -n "$ip" ] || ip=$(hostname 2>/dev/null || echo localhost)
    if [ "$HAVE_SYSTEMD" = yes ] && [ "$START" = yes ]; then
        echo "Open http://$ip:$PORT to set up Hearth."
    else
        echo "Start it: sudo -u hearth $PREFIX/hearth-server   then open http://$ip:$PORT"
    fi
    if [ -z "$MUSIC" ]; then echo "The setup in the web app asks for your music folders (or set HEARTH_MUSIC in /etc/default/hearth)."; fi
else
    if [ "$HAVE_SYSTEMD" = yes ] && [ "$START" = yes ]; then
        echo "The bridge is running and finds your Hearth server by itself; set it up there: Settings → Devices."
    else
        echo "Start it: sudo -u hearth $PREFIX/hearth-bridge --state $DATA/bridge-state.json $BRIDGE_ARGS"
    fi
fi
