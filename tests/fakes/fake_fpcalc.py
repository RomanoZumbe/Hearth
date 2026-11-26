#!/usr/bin/env python3
"""A fake Chromaprint `fpcalc` for tests: reads raw s16le audio from stdin (-rate, -channels) and
"fingerprints" it by its pitch (zero crossings of the loud part): FINGERPRINT=fp-<Hz rounded to
10>, DURATION=<seconds>. Logs each call to HEARTH_FAKE_FPCALC_LOG."""
import json, os, struct, sys

args = sys.argv[1:]
if "-version" in args:
    print("fpcalc version 1.5.1 (fake)")
    sys.exit(0)
rate = int(args[args.index("-rate") + 1]) if "-rate" in args else 44100
ch = int(args[args.index("-channels") + 1]) if "-channels" in args else 2
data = sys.stdin.buffer.read()
n = len(data) // 2
s = struct.unpack(f"<{n}h", data[: n * 2])[::ch]
# the longest stretch without a long quiet gap is the tone; count its zero crossings
loud_idx = [i for i, x in enumerate(s) if abs(x) > 300]
secs = len(s) / rate
freq = 0
if loud_idx:
    best, start, prev = (0, 0), loud_idx[0], loud_idx[0]
    for i in loud_idx[1:] + [10**12]:
        if i - prev > rate // 20:  # 50 ms of quiet ends a stretch
            if prev - start > best[1] - best[0]:
                best = (start, prev)
            start = i
        prev = i
    a0, a1 = best
    seg = s[a0:a1 + 1]
    crossings = sum(1 for x, y in zip(seg, seg[1:]) if (x < 0) != (y < 0))
    span = max((a1 - a0) / rate, 1e-9)
    freq = int(round(crossings / 2 / span / 10.0)) * 10
log = os.environ.get("HEARTH_FAKE_FPCALC_LOG")
if log:
    with open(log, "a") as f:
        f.write(json.dumps({"args": args, "seconds": round(secs, 2), "freq": freq}) + "\n")
print(f"DURATION={int(secs)}")
print(f"FINGERPRINT=fp-{freq}")
