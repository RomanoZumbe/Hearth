#!/usr/bin/env python3
"""A fake `eject` for tests: takes the disc out of a fake drive (removes
HEARTH_CD_STATUS_DIR/<drive>.inserted) and notes it in <drive>.ejected."""
import os, sys

drive = os.path.basename(sys.argv[-1])
st = os.environ["HEARTH_CD_STATUS_DIR"]
marker = os.path.join(st, f"{drive}.inserted")
if os.path.exists(marker):
    os.replace(marker, os.path.join(st, f"{drive}.out"))
with open(os.path.join(st, f"{drive}.ejected"), "a") as f:
    f.write("ejected\n")
