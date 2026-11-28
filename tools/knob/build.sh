#!/usr/bin/env bash
# Build the Hearth knob firmware (plugins/knob/firmware) inside Docker: nothing is installed
# on the host. Produces build/hearth-knob.bin (the app) and build/hearth-knob-merged.bin (one
# image with bootloader, partition table and app, to flash at 0x0), and prints how to flash.
set -euo pipefail
IDF_IMAGE=espressif/idf:v5.3.2
ROOT=$(cd "$(dirname "$0")/../.." && pwd)
FW="$ROOT/plugins/knob/firmware"
run() {
    docker run --rm -u "$(id -u):$(id -g)" -e HOME=/project/build/.home -e IDF_COMPONENT_CACHE_PATH=/project/build/.home/cache \
        -v "$FW:/project" -w /project "$IDF_IMAGE" bash -lc "$*"
}
mkdir -p "$FW/build/.home"
run 'git config --global --add safe.directory "*" 2>/dev/null; idf.py build'
run 'cd build && python -m esptool --chip esp32s3 merge_bin -o hearth-knob-merged.bin @flash_args'
ls -l "$FW/build/hearth-knob.bin" "$FW/build/hearth-knob-merged.bin"
cat <<MSG

Flash (replaces the factory firmware; restore with hardware/knob/factory-flash-16MB.bin):
  uvx --from 'esptool==4.8.1' esptool.py --chip esp32s3 --port /dev/ttyACM0 --baud 921600 \\
      write_flash 0x0 $FW/build/hearth-knob-merged.bin
Watch its events:
  python3 -m serial.tools.miniterm /dev/ttyACM0 115200   (or: cat /dev/ttyACM0)
MSG
