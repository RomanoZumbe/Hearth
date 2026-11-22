#!/bin/sh
# Install Hearth as a systemd user service.
#
#   contrib/systemd/install.sh                      server with ./hearth.toml
#   contrib/systemd/install.sh server /path/to.toml server with another config
#   contrib/systemd/install.sh bridge "--name Kitchen"    a bridge (this machine's sound cards and audio)
#   contrib/systemd/install.sh migrate              turn an installed hearth-endpoint service into a bridge
#   contrib/systemd/install.sh endpoint "args"      the old hearth-endpoint (deprecated)
#
# Then: systemctl --user enable --now hearth   (or hearth-bridge)
# To start at boot without logging in:  loginctl enable-linger "$USER"
set -e
ROOT=$(cd "$(dirname "$0")/../.." && pwd)
DIR="${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user"
mkdir -p "$DIR"

# Old hearth-endpoint flags → hearth-bridge flags. --device, --name, --id, --server, --format
# and --key mean the same; system sound was opt-in (--capture) and is now offered unless
# --no-system-sound; one card per process becomes single-card mode (--device).
map_endpoint_args() {
    capture=no out=""
    for a in $1; do
        case "$a" in
            --capture) capture=yes ;;
            *) out="$out $a" ;;
        esac
    done
    case " $out " in *" --device "* | *" -d "*) ;; *) out="$out --device default" ;; esac
    [ "$capture" = yes ] || out="$out --no-system-sound"
    echo "$out" | sed 's/^ *//'
}

case "${1:-server}" in
    server)
        CONF=$(realpath "${2:-$ROOT/hearth.toml}")
        [ -f "$CONF" ] || { echo "config not found: $CONF" >&2; exit 1; }
        sed -e "s|@ROOT@|$ROOT|g" -e "s|@CONF@|$CONF|g" "$ROOT/contrib/systemd/hearth.service.in" > "$DIR/hearth.service"
        UNIT=hearth ;;
    bridge)
        sed -e "s|@ROOT@|$ROOT|g" -e "s|@ARGS@|${2:-}|g" "$ROOT/contrib/systemd/hearth-bridge.service.in" > "$DIR/hearth-bridge.service"
        UNIT=hearth-bridge ;;
    migrate)
        OLD="$DIR/hearth-endpoint.service"
        [ -f "$OLD" ] || { echo "no hearth-endpoint service installed ($OLD)" >&2; exit 1; }
        ARGS=$(sed -n 's|^ExecStart=[^ ]*hearth-endpoint *||p' "$OLD")
        NEW=$(map_endpoint_args "$ARGS")
        sed -e "s|@ROOT@|$ROOT|g" -e "s|@ARGS@|$NEW|g" "$ROOT/contrib/systemd/hearth-bridge.service.in" > "$DIR/hearth-bridge.service"
        echo "hearth-endpoint $ARGS"
        echo "  → hearth-bridge $NEW"
        echo "switch over:  systemctl --user disable --now hearth-endpoint && systemctl --user enable --now hearth-bridge"
        echo "(the old unit file stays in $DIR; remove it yourself once the bridge runs)"
        echo "Drop --device to offer all of this machine's sound cards and inputs."
        UNIT=hearth-bridge ;;
    endpoint)
        echo "note: hearth-endpoint is deprecated; consider: $0 bridge \"$(map_endpoint_args "${2:-}")\"" >&2
        sed -e "s|@ROOT@|$ROOT|g" -e "s|@ARGS@|${2:-}|g" "$ROOT/contrib/systemd/hearth-endpoint.service.in" > "$DIR/hearth-endpoint.service"
        UNIT=hearth-endpoint ;;
    *) echo "usage: $0 [server [config] | bridge \"args\" | migrate | endpoint \"args\"]" >&2; exit 1 ;;
esac
[ -x "$ROOT/target/release/hearth" ] || echo "note: build first with: cargo build --release" >&2
systemctl --user daemon-reload
echo "installed $DIR/$UNIT.service"
echo "start now and at login:  systemctl --user enable --now $UNIT"
echo "logs:                    journalctl --user -u $UNIT -f"
echo "start at boot (no login): loginctl enable-linger $USER"
