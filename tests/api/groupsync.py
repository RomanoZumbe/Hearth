"""Group sync phase 3: Hearth measures where self-buffering devices really are.

A fake MPD (starts 700 ms after its first stream bytes, runs 300 ppm fast, reports `elapsed`
in ms) and a fake Sonos (2.3 s, 200 ppm slow, whole-second RelTime) play Hearth's stream in
their own zones at the same time. The fakes log when position 0 was "heard"; Hearth's measured
delay and drift (GET /api/zones/{id}/sync, and the signal path's health line) must match that
truth: MPD within 5 ms, Sonos within 25 ms. Hearth's own outputs report its clock."""
import json, os, sys, time, urllib.request

B = os.environ.get("HEARTH_URL", "http://127.0.0.1:9350")
MPD_LOG, SONOS_LOG = sys.argv[1], sys.argv[2]
MPD_DELAY, MPD_PPM = 700.0, 300.0
SONOS_DELAY, SONOS_PPM = 2300.0, -200.0
ok = fail = 0


def check(name, cond, info=""):
    global ok, fail
    ok, fail = (ok + 1, fail) if cond else (ok, fail + 1)
    print("PASS" if cond else "FAIL", name, "" if cond else info, flush=True)


def call(method, path, body=None):
    r = urllib.request.Request(B + path, method=method, data=json.dumps(body).encode() if body is not None else None, headers={"content-type": "application/json"})
    with urllib.request.urlopen(r, timeout=15) as res:
        t = res.read()
        return json.loads(t) if t else None


api = lambda path, body=None: call("POST" if body is not None else "GET", path, body)


def wait(cond, timeout=10):
    end = time.time() + timeout
    while time.time() < end:
        try:
            v = cond()
            if v:
                return v
        except Exception:
            pass
        time.sleep(0.2)
    return None


def zone_of(oid):
    return next((z["id"] for z in api("/api/zones") if any(o["id"] == oid for o in z["outputs"])), None)


def measured(zid, oid):
    return next((o for o in api(f"/api/zones/{zid}/sync")["outputs"] if o["output_id"] == oid), {}).get("measured")


def truth(zero_unix, start_ms, ppm, now):
    """Delay (ms) of a device that heard position 0 at `zero_unix` (s) and runs `ppm` fast, for
    a stream Hearth meant to start at `start_ms` (Unix ms), at time `now` (s)."""
    return (zero_unix * 1000 - start_ms) - (now - zero_unix) * 1000 * ppm * 1e-6


MPD = wait(lambda: next((o["id"] for o in api("/api/outputs") if o["kind"] == "mpd"), None))
SONOS = wait(lambda: next((o["id"] for o in api("/api/outputs") if o["kind"] == "upnp" and o["name"] == "Fake Kitchen"), None))
NUL = "null-1"
check("fake MPD and fake Sonos present", MPD and SONOS, (MPD, SONOS))
album = api("/api/albums")[0]
zm, zs, zn = zone_of(MPD), zone_of(SONOS), zone_of(NUL)
for z in (zm, zs, zn):
    api(f"/api/zones/{z}/queue", {"album_id": album["id"], "mode": "replace"})
check("all three play", wait(lambda: all(next(x for x in api("/api/zones") if x["id"] == z)["state"] == "playing" for z in (zm, zs, zn))))

# ---- MPD: millisecond positions
m = wait(lambda: (lambda e: e if e and e.get("drift_ppm") is not None else None)(measured(zm, MPD)), 40)
now = time.time()
check("MPD measured, with drift after 20 s", m and m["method"] == "position" and m["samples"] >= 15, m)
streams = json.load(open(MPD_LOG))["streams"]
zero = streams[-1].get("zero_unix") if streams else None
if m and zero:
    t = truth(zero, m["stream_start_unix_ms"], MPD_PPM, now)
    check("MPD delay matches the device (within 5 ms)", abs(m["delay_ms"] - t) < 5, (m["delay_ms"], round(t, 1)))
    # it starts 700 ms after the first bytes, which Hearth sends its lead time (400 ms) early
    check("…about 700 − 400 ms behind", abs(m["delay_ms"] - (MPD_DELAY - 400)) < 150, m["delay_ms"])
    check("MPD drift matches (+300 ppm ± 40)", abs(m["drift_ppm"] - MPD_PPM) < 40, m["drift_ppm"])
    check("…accuracy a few ms", m["accuracy_ms"] < 5, m["accuracy_ms"])
else:
    check("MPD delay matches the device (within 5 ms)", False, (m, zero))

# ---- Sonos: whole seconds, timed at the tick
s = wait(lambda: (lambda e: e if e and e["samples"] >= 10 else None)(measured(zs, SONOS)), 30)
now = time.time()
ev = [e for e in json.load(open(SONOS_LOG))["events"] if e["ev"] == "zero" and e["who"] == "B"]
check("Sonos measured from whole seconds", s and s["method"] == "ticks", s)
if s and ev:
    t = truth(ev[-1]["zero_unix"], s["stream_start_unix_ms"], SONOS_PPM, now)
    check("Sonos delay matches the speaker (within 25 ms)", abs(s["delay_ms"] - t) < 25, (s["delay_ms"], round(t, 1)))
    check("…accuracy under 25 ms", s["accuracy_ms"] < 25, s["accuracy_ms"])
    if s.get("drift_ppm") is not None:
        check("Sonos drift has the right sign and size (−200 ppm ± 150)", abs(s["drift_ppm"] - SONOS_PPM) < 150, s["drift_ppm"])
else:
    check("Sonos delay matches the speaker (within 25 ms)", False, (s, ev[-1:]))

# ---- shown in the signal path, Hearth's own output reports its clock
def health(zid, oid):
    br = next((b for b in (next(x for x in api("/api/zones") if x["id"] == zid).get("signal_path") or {}).get("outputs", []) if b["output_id"] == oid), {})
    return br.get("health") or {}


# measurement-only changes reach the signal path at most every 2 s
h = wait(lambda: (lambda h: h if h.get("drift_ppm") is not None else None)(health(zm, MPD)), 6) or health(zm, MPD)
check("signal path health shows the measured delay and drift", h.get("measured_delay_ms") is not None and abs(h["measured_delay_ms"] - m["delay_ms"]) < 50 and h.get("drift_ppm") is not None, h)
n = next(o for o in api(f"/api/zones/{zn}/sync")["outputs"] if o["output_id"] == NUL)
check("Hearth's own output: its clock, nothing measured", n["clock"] == "hearth" and n["measured"] is None, n)
o = next(o for o in api(f"/api/zones/{zm}/sync")["outputs"] if o["output_id"] == MPD)
check("MPD listed as measured", o["clock"] == "measured", o)

# ---- stopping ends the measurement
for z in (zm, zs, zn):
    api(f"/api/zones/{z}/control", {"action": "stop"})
check("stopped: no measurement", wait(lambda: measured(zm, MPD) is None and measured(zs, SONOS) is None, 6))

print(json.dumps({"failures": fail, "ok": ok}, separators=(",", ":")))
