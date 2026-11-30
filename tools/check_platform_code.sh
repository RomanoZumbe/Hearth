#!/bin/sh
# The platform rule (plan/windows.md): code that depends on the operating system lives in
# crates/hearth-core/src/platform/ only. Elsewhere this finds, outside comments:
#   - cfg(target_os …), cfg(unix), cfg(windows), target_family, cfg!(…) on the system;
#   - std::os::unix / windows / linux / fd, libc::, tokio::signal::unix, the windows crate;
#   - Linux and Windows system paths in strings ("/proc/…", "/sys/…", "/dev/…", "/etc/…",
#     "/run/…", C:\…, %ProgramData%).
# A line that really needs one (a test feeding a hostile path, say) ends with `// platform-ok`.
# Exit status 1 when something is found.
set -u
cd "$(dirname "$0")/.." || exit 2
pattern='cfg!?\((not\()?(any\()?(target_os|unix|windows|target_family)|std::os::(unix|windows|linux|fd)|\blibc::|tokio::signal::(unix|windows)|\bwindows::Win32|\bwindows_service::|"/(proc|sys|dev|etc|run)(/|")|"[A-Za-z]:\\\\|%ProgramData%|%APPDATA%'
files=$(find src crates/hearth-core/src crates/hearth-bridge/src -name '*.rs' -not -path 'crates/hearth-core/src/platform/*' | sort)
# shellcheck disable=SC2086
found=$(grep -nE "$pattern" $files | grep -vE '^[^:]+:[0-9]+:\s*//' | grep -v '// platform-ok' || true)
if [ -n "$found" ]; then
    echo "Operating-system specific code outside crates/hearth-core/src/platform/:"
    echo "$found"
    echo "Move it behind a platform interface (or mark a deliberate test line with // platform-ok)."
    exit 1
fi
echo "platform rule: ok ($(echo "$files" | wc -l) files)"
