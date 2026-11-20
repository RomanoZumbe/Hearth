#!/bin/sh
# Install Hearth as a systemd user service.
#
#   contrib/systemd/install.sh                      server with ./hearth.toml
#   contrib/systemd/install.sh server /path/to.toml server with another config
#   contrib/systemd/install.sh endpoint "--name Kitchen --capture"   an endpoint
#
# Then: systemctl --user enable --now hearth   (or hearth-endpoint)
# To start at boot without logging in:  loginctl enable-linger "$USER"
set -e
ROOT=$(cd "$(dirname "$0")/../.." && pwd)
DIR="${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user"
mkdir -p "$DIR"
case "${1:-server}" in
    server)
        CONF=$(realpath "${2:-$ROOT/hearth.toml}")
        [ -f "$CONF" ] || { echo "config not found: $CONF" >&2; exit 1; }
        sed -e "s|@ROOT@|$ROOT|g" -e "s|@CONF@|$CONF|g" "$ROOT/contrib/systemd/hearth.service.in" > "$DIR/hearth.service"
        UNIT=hearth ;;
    endpoint)
        sed -e "s|@ROOT@|$ROOT|g" -e "s|@ARGS@|${2:-}|g" "$ROOT/contrib/systemd/hearth-endpoint.service.in" > "$DIR/hearth-endpoint.service"
        UNIT=hearth-endpoint ;;
    *) echo "usage: $0 [server [config] | endpoint \"args\"]" >&2; exit 1 ;;
esac
[ -x "$ROOT/target/release/hearth" ] || echo "note: build first with: cargo build --release" >&2
systemctl --user daemon-reload
echo "installed $DIR/$UNIT.service"
echo "start now and at login:  systemctl --user enable --now $UNIT"
echo "logs:                    journalctl --user -u $UNIT -f"
echo "start at boot (no login): loginctl enable-linger $USER"
