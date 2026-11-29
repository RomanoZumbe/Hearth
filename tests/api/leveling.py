"""Playback fine-tuning plan, phases 3 and 4: the peak limiter at the end of the chain and
loudness-matched EQ and room correction. Noise shaped like the reference music spectrum (pink,
tilted −3 dB/octave more above 1 kHz; see src/loudness.rs) plays from the capture input on a
virtual output that records its peaks and K-weighted power (HEARTH_TEST_LEVELS=1): everything
is measured digitally and nothing is ever heard. With plain pink noise the measured change
would differ from the prediction by up to ~1 dB for these curves (the tilt counts the highs
less), which is why the test signal follows the reference."""
import json, math, os, time, urllib.error, urllib.request

B = os.environ.get("HEARTH_URL", "http://127.0.0.1:9350")
ok = fail = 0
CEIL = 10 ** (-1 / 20)  # −1 dBTP; a sample peak is never above the true peak


def check(name, cond, info=""):
    global ok, fail
    ok, fail = (ok + 1, fail) if cond else (ok, fail + 1)
    print("PASS" if cond else "FAIL", name, "" if cond else info, flush=True)


def api(path, body=None, method=None):
    r = urllib.request.Request(B + path, data=json.dumps(body).encode() if body is not None else None, headers={"content-type": "application/json"}, method=method)
    with urllib.request.urlopen(r, timeout=30) as res:
        t = res.read()
        return json.loads(t) if t else None


def wait(cond, t=10):
    end = time.time() + t
    while time.time() < end:
        v = cond()
        if v:
            return v
        time.sleep(0.1)
    return cond()


OUT = "null-1"
zone = lambda: next(z for z in api("/api/zones") if any(o["id"] == OUT for o in z["outputs"]))


def measure(settle=2.5, span=2.0):
    """After a change has reached the output: (K-weighted level dB, highest peak) over `span` s."""
    time.sleep(settle + span)
    r = api(f"/api/test/levels/{OUT}")
    lo, hi = -span * 1000 - 100, -100
    pw = [w for t, w in r["power"] if lo <= t <= hi]
    pk = [p for t, p in r["levels"] if lo <= t <= hi]
    if not pw:
        return None, None
    return 10 * math.log10(max(1e-12, sum(pw) / len(pw))), max(pk)


def path_has_limiter():
    return '"limiter"' in json.dumps(zone().get("signal_path") or {})


def eq(**kw):
    body = {"enabled": True, "preamp_db": 0.0, "auto_preamp": True, "bands": BANDS, **kw}
    return api(f"/api/outputs/{OUT}/eq", body, "PUT")


BANDS = [
    {"kind": "low_shelf", "freq": 120.0, "gain_db": 6.0, "q": 0.7, "enabled": True},
    {"kind": "peak", "freq": 400.0, "gain_db": 3.0, "q": 1.0, "enabled": True},
]

# ---- pink noise playing, nothing in the chain
api(f"/api/zones/{zone()['id']}/input", {"id": "local"})
check("the capture input plays", wait(lambda: zone()["state"] == "playing", 10))
off, off_peak = measure(3.0)
check("the plain level is measured", off is not None and off_peak > 0.2, (off, off_peak))
check("nothing can exceed full scale: no peak limiter in the signal path", not path_has_limiter(), zone().get("signal_path"))

# ---- an EQ saved the old way (automatic preamp, no level): reads as matched
eq()
got = api(f"/api/outputs/{OUT}/eq")["eq"]
check("an EQ without a level keeps its old switch (migration: automatic preamp → matched)", got["auto_preamp"] is True and got.get("level") in (None, "matched"), got)
on, on_peak = measure()
check("matched: switching the EQ on keeps the K-weighted loudness within ±0.5 dB", on is not None and abs(on - off) <= 0.5, (round(on - off, 2) if on is not None else None))
check("matched: peaks stay at or under −1 dBTP (the limiter catches them)", on_peak is not None and on_peak <= CEIL * 1.005, on_peak)
check("…and the limiter is shown in the signal path", wait(path_has_limiter, 5), zone().get("signal_path"))

# ---- safe: lowered by the largest boost, so quieter than without the EQ
eq(level="safe")
safe, safe_peak = measure()
check("safe: quieter than with the EQ off (lowered by the whole +6 dB boost)", safe is not None and safe < off - 1.0, (safe, off))
check("safe: no peak over full scale", safe_peak is not None and safe_peak <= 1.0, safe_peak)
check("safe: nothing can exceed full scale, so the limiter is idle", wait(lambda: not path_has_limiter(), 5), zone().get("signal_path"))

# ---- manual with no preamp: louder, and still capped by the limiter
eq(level="manual", auto_preamp=False)
got = api(f"/api/outputs/{OUT}/eq")["eq"]
check("the level mode is stored", got.get("level") == "manual" and got["auto_preamp"] is False, got)
man, man_peak = measure()
check("manual at 0 dB preamp: louder than with the EQ off", man is not None and man > off + 1.0, (man, off))
check("manual: peaks still capped at −1 dBTP by the limiter", man_peak is not None and man_peak <= CEIL * 1.005, man_peak)

# ---- a cut: matched makes up the lost loudness
api(f"/api/outputs/{OUT}/eq", {"enabled": True, "preamp_db": 0.0, "auto_preamp": True, "level": "matched", "bands": [{"kind": "peak", "freq": 300.0, "gain_db": -6.0, "q": 0.7, "enabled": True}]}, "PUT")
cut, _ = measure()
check("matched: a cut is made up, the loudness stays within ±0.5 dB", cut is not None and abs(cut - off) <= 0.5, (round(cut - off, 2) if cut is not None else None))

# ---- EQ off again: back to the plain level, the limiter idle
api(f"/api/outputs/{OUT}/eq", None, "DELETE")
back, _ = measure()
check("EQ removed: the level is back", back is not None and abs(back - off) <= 0.3, (back, off))
check("…and the limiter idle again", wait(lambda: not path_has_limiter(), 5), zone().get("signal_path"))

# ---- room correction: matched by default (A/B equally loud)
corr = lambda **c: api(f"/api/outputs/{OUT}/correction", {"version": 1, "enabled": True, "headroom": {"auto": True, "db": 0}, "peq": [], "speakers": {}, "source": "manual", **c}, "PUT")
r = corr(peq=[{"kind": "peak", "freq": 200.0, "gain_db": 5.0, "q": 0.8, "enabled": True, "channel": "both"}])
check("a correction with automatic headroom compensates its loudness (a small negative level)", -3.0 < r.get("headroom_db", 0) < 0, r.get("headroom_db"))
c_on, c_peak = measure()
check("matched correction: on/off within ±0.5 dB", c_on is not None and abs(c_on - off) <= 0.5, (round(c_on - off, 2) if c_on is not None else None))
check("matched correction: peaks at or under −1 dBTP", c_peak is not None and c_peak <= CEIL * 1.005, c_peak)
r = corr(headroom={"auto": True, "db": 0, "mode": "safe"}, peq=[{"kind": "peak", "freq": 200.0, "gain_db": 5.0, "q": 0.8, "enabled": True, "channel": "both"}])
check("safe correction: lowered by the largest boost", r.get("headroom_db", 0) < -4.5, r.get("headroom_db"))
check("…and stored", api(f"/api/outputs/{OUT}/correction")["correction"]["headroom"].get("mode") == "safe")
api(f"/api/outputs/{OUT}/correction", None, "DELETE")
api(f"/api/zones/{zone()['id']}/control", {"action": "stop"})

print(json.dumps({"ok": ok, "fail": fail}))
raise SystemExit(1 if fail else 0)
