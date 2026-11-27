#!/usr/bin/env python3
"""A fake `cd-paranoia` for tests (`-w N file` for a WAV, `-r N -` for raw PCM on stdout, as
the bridge reads): "reads" track N of a fake drive by copying
HEARTH_FAKE_CD_DIR/<drive>/NN.wav to the output, at `speed` times real time (the file `speed`
there, default 40). A track listed in the file `damaged` comes out with a few samples changed
and reports read problems on stderr (as `-e` would). Logs its arguments to `log` there."""
import os, sys, time

args = sys.argv[1:]
if "--version" in args:
    print("cd-paranoia 10.2+2.0.1 (fake)")
    sys.exit(0)
dev = args[args.index("-d") + 1]
raw = "-r" in args  # raw PCM (no WAV header), "-": to stdout
flag = "-r" if raw else "-w"
n = int(args[args.index(flag) + 1])
out = args[args.index(flag) + 2]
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
if raw:
    data = data[44:]
chunk = 44100 * 4 // 10  # 0.1 s of audio
f = sys.stdout.buffer if out == "-" else open(out, "wb")
for i in range(0, len(data), chunk):
    f.write(data[i:i + chunk])
    f.flush()
    time.sleep(0.1 / speed)
if f is not sys.stdout.buffer:
    f.close()
print("Done.", file=sys.stderr)
