#!/bin/sh
# Test a release archive's install.sh in a throwaway Debian 12 container (release plan, phase 4):
#   tools/test_install.sh x86_64            target/release-dist/hearth-<version>-linux-x86_64.tar.gz
#   tools/test_install.sh aarch64           ...the arm64 archive, in an arm64 container (qemu binfmt)
#   HEARTH_ARCHIVE=FILE tools/test_install.sh x86_64    another archive (a downloaded release)
# Installs the server with a music folder, starts it by hand (no systemd in the container),
# checks /api/status (version) and a scan, installs again over it (an update: data kept), installs
# a bridge, then uninstalls (data kept) and purges. Prints PASS/FAIL lines; exits 1 on a failure.
# Needs: Docker; for aarch64 qemu-user registered with binfmt_misc.
set -e
cd "$(dirname "$0")/.."
ARCH=${1:-x86_64}
case "$ARCH" in
    x86_64) PLATFORM=linux/amd64 ;;
    aarch64) PLATFORM=linux/arm64 ;;
    *) echo "usage: tools/test_install.sh x86_64|aarch64" >&2; exit 2 ;;
esac
# HEARTH_ARCHIVE: an archive from elsewhere (tools/check_release.sh: a downloaded release)
ARCHIVE=${HEARTH_ARCHIVE:-$(ls -t target/release-dist/hearth-*-linux-"$ARCH".tar.gz 2>/dev/null | head -1)}
[ -n "$ARCHIVE" ] || { echo "no archive for $ARCH in target/release-dist (tools/build_release.sh $ARCH)" >&2; exit 1; }
VERSION=$(basename "$ARCHIVE" | sed "s/^hearth-\(.*\)-linux-$ARCH.tar.gz$/\1/")
echo "testing $ARCHIVE ($VERSION) on $PLATFORM"

# a tiny music folder: one silent FLAC-less WAV file is enough for a scan to find a track
MUSIC=$(mktemp -d "${TMPDIR:-/tmp}/hearth-install-music.XXXXXX")
mkdir -p "$MUSIC/Test Artist/Test Album"
chmod -R a+rX "$MUSIC"  # mktemp makes it private; the hearth user in the container reads it
python3 - "$MUSIC/Test Artist/Test Album/01 Test.wav" <<'EOF'
import struct, sys
data = bytes(16000)
h = b"RIFF" + struct.pack("<I", 36 + len(data)) + b"WAVEfmt " + struct.pack("<IHHIIHH", 16, 1, 1, 8000, 16000, 2, 16) + b"data" + struct.pack("<I", len(data))
open(sys.argv[1], "wb").write(h + data)
EOF
chmod a+r "$MUSIC/Test Artist/Test Album/01 Test.wav"

case "$ARCHIVE" in /*) ;; *) ARCHIVE="$PWD/$ARCHIVE" ;; esac
docker run --rm --platform "$PLATFORM" \
    -v "$ARCHIVE":/tmp/hearth.tar.gz:ro -v "$MUSIC":/music:ro \
    -e VERSION="$VERSION" debian:bookworm bash -c '
set -u
fail=0
check() { if [ "$2" = 0 ]; then echo "PASS $1"; else echo "FAIL $1 ${3:-}"; fail=1; fi; }
get() {  # GET a path from the local server, print the body
    exec 3<>/dev/tcp/127.0.0.1/9330 || return 1
    printf "GET %s HTTP/1.0\r\nHost: localhost\r\n\r\n" "$1" >&3
    sed "1,/^\r$/d" <&3
    exec 3<&-
}
wait_up() { for i in $(seq 1 120); do get /api/status > /tmp/st 2>/dev/null && grep -q "\"version\"" /tmp/st && return 0; sleep 0.5; done; return 1; }
cd /tmp && tar xzf hearth.tar.gz && cd hearth-*-linux-*

./install.sh --server --music /music > /tmp/install.log 2>&1; check "install.sh --server" $? "$(tail -3 /tmp/install.log)"
id hearth > /dev/null 2>&1; check "the hearth user exists" $?
test -x /opt/hearth/hearth -a -x /opt/hearth/hearth-bridge -a -f /opt/hearth/web/index.html; check "the program in /opt/hearth" $?
grep -q "^HEARTH_MUSIC=\"/music\"" /etc/default/hearth; check "the music folder in /etc/default/hearth" $? "$(cat /etc/default/hearth)"
test ! -e /var/lib/hearth/hearth.toml; check "…and no config file needed" $?
test -x /opt/hearth/hearth-server; check "the start script" $?
test -d /var/lib/hearth/themes -a -d /var/lib/hearth/plugins/milkdrop; check "themes and plugins in the data folder" $?
grep -q "Start it:" /tmp/install.log; check "without systemd it says how to start Hearth" $?
test "$(stat -c %U /var/lib/hearth/themes)" = hearth; check "the data belongs to hearth" $?

echo "HEARTH_UPDATE_CHECK=false  # tests never ask GitHub" >> /etc/default/hearth
su -s /bin/sh hearth -c "/opt/hearth/hearth-server > /tmp/hearth.log 2>&1 & echo \$! > /tmp/hearth.pid"
wait_up; check "the server answers /api/status" $? "$(tail -5 /tmp/hearth.log)"
grep -q "\"version\":\"$VERSION\"" /tmp/st; check "…with the archive version $VERSION" $? "$(cat /tmp/st)"
for i in $(seq 1 60); do get /api/status > /tmp/st2 2>/dev/null; grep -q "\"tracks\":1[,}]" /tmp/st2 && break; sleep 0.5; done
grep -q "\"tracks\":1[,}]" /tmp/st2; check "the music folder was scanned (1 track)" $? "$(head -c 400 /tmp/st2)"
test -f /var/lib/hearth/hearth.db; check "the database in /var/lib/hearth" $?
kill "$(cat /tmp/hearth.pid)"; sleep 2

echo "# my change" >> /etc/default/hearth
mkdir -p /var/lib/hearth/themes/custom-mine && touch /var/lib/hearth/themes/custom-mine/theme.toml
./install.sh --server > /tmp/install2.log 2>&1; check "install.sh again (an update)" $? "$(tail -3 /tmp/install2.log)"
grep -q "# my change" /etc/default/hearth; check "…keeps the settings" $?
test -f /var/lib/hearth/hearth.db -a -d /var/lib/hearth/themes/custom-mine; check "…keeps the database and themes made in the app" $?

./install.sh --bridge --bridge-args "--name Test" > /tmp/install3.log 2>&1; check "install.sh --bridge" $? "$(tail -3 /tmp/install3.log)"
grep -q "Test" /etc/default/hearth-bridge; check "…with its flags in /etc/default/hearth-bridge" $?
/opt/hearth/hearth-bridge --version | grep -q "$VERSION"; check "the bridge reports $VERSION" $? "$(/opt/hearth/hearth-bridge --version 2>&1)"

/opt/hearth/uninstall.sh > /dev/null 2>&1; check "uninstall.sh" $?
test ! -e /opt/hearth -a -f /var/lib/hearth/hearth.db; check "…removes the program, keeps the data" $?
cd /tmp/hearth-*-linux-* && ./uninstall.sh --purge > /dev/null 2>&1; check "uninstall.sh --purge" $?
test ! -e /var/lib/hearth -a ! -e /etc/default/hearth && ! id hearth > /dev/null 2>&1; check "…removes the data, the settings and the user" $?
exit $fail
'
