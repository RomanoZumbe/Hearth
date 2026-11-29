#!/bin/sh
# Remove Hearth installed by install.sh.
#
#   sudo ./uninstall.sh           remove the program and services; keep your data (/var/lib/hearth)
#   sudo ./uninstall.sh --purge   ...and remove your data and the hearth user too
#
# (A copy lives in /opt/hearth/uninstall.sh after installing.)
set -e
PREFIX=/opt/hearth
DATA=/var/lib/hearth
PURGE=no
case "${1:-}" in
    --purge) PURGE=yes ;;
    "") ;;
    -h|--help) sed -n '2,7p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
    *) echo "uninstall.sh: unknown option $1 (see --help)" >&2; exit 2 ;;
esac
[ "$(id -u)" = 0 ] || { echo "uninstall.sh: run it as root (sudo …)" >&2; exit 1; }

for unit in hearth hearth-bridge; do
    if [ -d /run/systemd/system ] && command -v systemctl > /dev/null; then
        systemctl disable --now "$unit" > /dev/null 2>&1 || true
    fi
    if [ -f "/etc/systemd/system/$unit.service" ]; then rm -f "/etc/systemd/system/$unit.service"; fi
done
if [ -d /run/systemd/system ] && command -v systemctl > /dev/null; then systemctl daemon-reload; fi
if [ -f /etc/default/hearth-bridge ]; then rm -f /etc/default/hearth-bridge; fi
if [ "$PURGE" = yes ] && [ -f /etc/default/hearth ]; then rm -f /etc/default/hearth; fi
if [ -d "$PREFIX" ]; then rm -rf "${PREFIX:?}"; fi

if [ "$PURGE" = yes ]; then
    if [ -d "$DATA" ]; then rm -rf "${DATA:?}"; fi
    if id hearth > /dev/null 2>&1; then
        if command -v userdel > /dev/null; then userdel hearth 2> /dev/null || true; else deluser hearth 2> /dev/null || true; fi
    fi
    echo "Hearth removed, with your data."
else
    echo "Hearth removed. Your data stays in $DATA (sudo ./uninstall.sh --purge removes it too)."
fi
