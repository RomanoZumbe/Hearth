#!/usr/bin/env python3
"""A fake `cd-paranoia` for tests: "reads" track N of a fake drive by copying
HEARTH_FAKE_CD_DIR/<drive>/NN.wav to the output, at `speed` times real time (the file `speed`
there, default 40). A track listed in the file `damaged` comes out with a few samples changed
and reports read problems on stderr (as `-e` would). Logs its arguments to `log` there."""
import os, sys, time

args = sys.argv[1:]
if "--version" in args:
    print("cd-paranoia 10.2+2.0.1 (fake)")
    sys.exit(0)
dev = args[args.index("-d") + 1]
n = int(args[args.index("-w") + 1])
out = args[args.index("-w") + 2]
d = os.path.join(os.environ["HEARTH_FAKE_CD_DIR"], os.path.basename(dev))
with open(os.path.join(d, "log"), "a") as f:
    f.write(" ".join(args) + "\n")
speed = float(open(os.path.join(d, "speed")).read()) if os.path.exists(os.path.join(d, "speed")) else 40.0
damaged = open(os.path.join(d, "damaged")).read().split() if os.path.exists(os.path.join(d, "damaged")) else []
data = bytearray(open(os.path.join(d, f"{n:02d}.wav"), "rb").read())
if str(n) in damaged:
    for k in range(3):
        print(f"##: 12 [skip] @ {1000 * (k + 1)}", file=sys.stderr, flush=True)
    for pos in range(1000, len(data) - 4, 40000):
        data[pos] ^= 0x55
chunk = 44100 * 4 // 10  # 0.1 s of audio
with open(out, "wb") as f:
    for i in range(0, len(data), chunk):
        f.write(data[i:i + chunk])
        f.flush()
        time.sleep(0.1 / speed)
print("Done.", file=sys.stderr)
