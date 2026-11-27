#!/usr/bin/env python3
"""A fake libcdio `cd-info` for tests: prints the disc in a fake drive. The drive's disc is
HEARTH_FAKE_CD_DIR/<drive id>/cdinfo.txt (written by the test in cd-info's format); no
HEARTH_CD_STATUS_DIR/<drive id>.inserted: no disc."""
import os, sys

args = sys.argv[1:]
if "--version" in args:
    print("cd-info version 2.1.0 (fake)")
    sys.exit(0)
dev = next((a.split("=", 1)[1] for a in args if a.startswith("--cdrom-device=")), "")
drive = os.path.basename(dev)
if not os.path.exists(os.path.join(os.environ["HEARTH_CD_STATUS_DIR"], f"{drive}.inserted")):
    print("cd-info: no disc", file=sys.stderr)
    sys.exit(1)
sys.stdout.write(open(os.path.join(os.environ["HEARTH_FAKE_CD_DIR"], drive, "cdinfo.txt")).read())
