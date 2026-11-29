"""Group sync phase 3: Hearth measures where self-buffering devices really are.

A fake MPD (starts 700 ms after its first stream bytes, runs 300 ppm fast, reports `elapsed`
in ms) and a fake Sonos (2.3 s, 200 ppm slow, whole-second RelTime) play Hearth's stream in
their own zones at the same time. The fakes log when position 0 was "heard"; Hearth's measured
delay and drift (GET /api/zones/{id}/sync, and the signal path's health line) must match that
truth: MPD within 5 ms, Sonos within 25 ms. Hearth's own outputs report its clock.

Phase 4: in a group of the MPD player and a (fake) bridge card, the player gets the full
network buffer again while the card still gets each chunk shortly before it plays, so its
volume reacts at once.

Phase 5: such groups start on silence, are measured, and start the music together: the card's
first sound and the moment each fake device "hears" the start of the music (where it is in its
stream, from its playback clock) agree: MPD within 10 ms, Sonos within 30 ms. With MPD and
Sonos in one group the faster MPD gets the difference as extra silence.

Phase 6: while the group plays, the devices' clocks drift (fakes: MPD +300 ppm, Sonos
−200 ppm). Everyone follows the reference device (the slowest at the start): after about 45 s
the card's applied delay and each device's true delay (from its playback clock and the
corrections Hearth made in its stream) still agree.

Phase 7: calibrated with a (simulated) phone, the MPD's 45 ms after its reported position
count: in a group the card then sounds together with what comes out of the player."""
import json, os, sys, time, urllib.error, urllib.request
sys.path.insert(0, os.path.join(os.path.dirname(__file__), "..", "fakes"))
from fake_bridge import FakeBridge  # noqa: E402
EP_PORT = int(os.environ.get("HEARTH_EP_PORT", "19362"))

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


def card_first_sound(card, n0):
    """Unix time (s) the bridge card plays the first non-silent sample after chunk `n0`."""
    rate, ch = card.configs[-1]
    for t, smp in card.chunks[n0:]:
        i = next((i for i, x in enumerate(smp) if abs(x) > 4), None)
        if i is not None:
            server_ns = t + (i // ch) * 1e9 / rate
            return time.time() - ((time.monotonic_ns() + fb.offset) - server_ns) / 1e9
    return None


def mpd_first_sound():
    rec = json.load(open(MPD_LOG))["streams"][-1]
    return rec["zero_unix"] + rec["first_sound_s"] / (1 + MPD_PPM * 1e-6) if "first_sound_s" in rec else None


def sonos_first_sound(who="B"):
    ev = json.load(open(SONOS_LOG))["events"]
    zero = [e for e in ev if e["ev"] == "zero" and e["who"] == who]
    snd = [e for e in ev if e["ev"] == "first_sound" and e["who"] == who]
    if not zero or not snd:
        return None
    return zero[-1]["zero_unix"] + snd[-1]["secs"] / (1 + SONOS_PPM * 1e-6)


def device_delay(zero_unix, ppm, start_ms, corr_ms, now):
    """True delay (ms) of a device now: where it is in its stream (from its clock) against
    Hearth's plan, with the audio Hearth added to its stream mapped back."""
    p_now = (now - zero_unix) * (1 + ppm * 1e-6) * 1000  # stream position playing now (ms)
    return (now * 1000 - start_ms) - p_now + corr_ms


def card_delay(zid):
    ms = next(x for x in api("/api/zones") if x["id"] == zid).get("measured_sync") or {}
    return next((o["delay_ms"] for o in ms.get("outputs", []) if o["output_id"] == C), None), ms


def truth(zero_unix, start_ms, ppm, now):
    """Delay (ms) of a device that heard position 0 at `zero_unix` (s) and runs `ppm` fast, for
    a stream Hearth meant to start at `start_ms` (Unix ms), at time `now` (s)."""
    return (zero_unix * 1000 - start_ms) - (now - zero_unix) * 1000 * ppm * 1e-6


with open(MPD_LOG + ".jump", "w") as f:  # no rebuffer left over from an earlier run
    f.write("0")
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
    # first reported after 20 s, where 40 ppm is only 0.8 ms: within the readings' scatter
    check("MPD drift matches (+300 ppm ± 80)", abs(m["drift_ppm"] - MPD_PPM) < 80, m["drift_ppm"])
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

# ---- phase 4: a mixed group feeds the player far ahead and the card just in time
fb = FakeBridge(EP_PORT, id="loft", name="Loft", outputs=[{"dev": "virtual-1", "name": "DAC", "max_rate": 192000}])
C = "br:loft:virtual-1"
check("fake bridge card online", wait(lambda: any(o["id"] == C for o in api("/api/outputs")), 10))
call("PUT", "/api/bridges/loft/devices/virtual-1", {"format": "s16"})
time.sleep(1.5)
zm, zc = zone_of(MPD), zone_of(C)
api(f"/api/zones/{zc}/group", {"zones": [zm]})
g = zone_of(C)
check("MPD player grouped with the bridge card", g == zone_of(MPD))
card = fb.cards["virtual-1"]
n_streams = len(json.load(open(MPD_LOG))["streams"])
n0 = len(card.chunks)
api(f"/api/zones/{g}/queue", {"album_id": album["id"], "mode": "replace"})
check("group plays", wait(lambda: next(x for x in api("/api/zones") if x["id"] == g)["state"] == "playing" and len(card.chunks) > n0 + 10, 8))
time.sleep(4)
rec = json.load(open(MPD_LOG))["streams"][-1]
first_byte = rec["zero_unix"] - MPD_DELAY / 1000
rate, bits, ch = rec["fmt"]
ahead_s = rec["bytes"] / (rate * ch * bits / 8) - (time.time() - first_byte)
check("the player gets the full network buffer again (≥ 6 s ahead)", len(json.load(open(MPD_LOG))["streams"]) > n_streams and ahead_s >= 6, round(ahead_s, 2))
print("  measured:", round(ahead_s, 2))
# phase 5: the group started together
cs, ms_ = card_first_sound(card, n0), mpd_first_sound()
check("start together: the card's first sound and the player's (within 10 ms)", cs and ms_ and abs(cs - ms_) < 0.010, (cs, ms_, round((cs - ms_) * 1000, 1)) if cs and ms_ else (cs, ms_))
print("  measured: card − MPD", round((cs - ms_) * 1000, 1) if cs and ms_ else None, "ms")
zg = next(x for x in api("/api/zones") if x["id"] == g)
check("zone: started from measurements, in sync", zg.get("measured_sync") and zg["measured_sync"]["starting"] is False and zg["measured_sync"]["target_ms"] > 0 and zg["in_sync"] is True, (zg.get("measured_sync"), zg.get("in_sync")))
# the card: each chunk arrives no earlier than lead (0.4 s) + 0.5 s + a little before it plays
leads = [(t - (a + fb.offset)) / 1e6 for (t, _), a in zip(card.chunks[n0 + 5:], card.arrivals[n0 + 5:])]
check("the bridge card still gets audio just in time (≤ 1.05 s ahead)", leads and max(leads) <= 1050 and min(leads) > 0, (min(leads), max(leads)) if leads else None)
print("  measured:", (round(min(leads)), round(max(leads))) if leads else None)
# its software volume applies to audio played about a second later, not 8 s
peak = lambda xs: max(abs(x) for x in xs)
before = peak(card.chunks[-1][1])
t_set = time.monotonic_ns() + fb.offset
call("POST", f"/api/outputs/{C}/volume", {"volume": 50})
quiet = wait(lambda: next((t for (t, s), a in zip(card.chunks, card.arrivals) if a + fb.offset > t_set + 50_000_000 and peak(s) < before * 0.2), None), 4)
check("bridge card volume: heard within about a second", quiet is not None and (quiet - t_set) / 1e6 < 1300, ((quiet - t_set) / 1e6) if quiet else None)
print("  measured:", round((quiet - t_set) / 1e6) if quiet else None)
br = lambda oid: next((b for b in (next(x for x in api("/api/zones") if x["id"] == g).get("signal_path") or {}).get("outputs", []) if b["output_id"] == oid), {})
step = lambda oid: next((s for s in br(oid).get("steps", []) if s["kind"] == "buffer"), None)
check("signal path: the player is sent 8 s ahead, the card only has its lead buffer", (step(MPD) or {}).get("label", "").startswith("Sent up to 8 s") and (step(C) or {}).get("label") == "Buffer", (step(MPD), step(C)))
# phase 6: 45 s later the card has followed the player's drift
start_target = zg["measured_sync"]["target_ms"]
time.sleep(max(0, 45 - (time.time() - cs)))
time.sleep(1.2)  # the zone publishes its sync state once a second
now = time.time()
cd, ms = card_delay(g)
m = measured(g, MPD)
rec = json.load(open(MPD_LOG))["streams"][-1]
dd = device_delay(rec["zero_unix"], MPD_PPM, m["stream_start_unix_ms"], m["corrections_ms"], now) if m else None
check("after 45 s the card still matches the player (within 3 ms)", cd is not None and dd is not None and abs(cd - dd) < 3, (cd, dd))
check("…having followed its drift (moved ≥ 8 ms since the start)", cd is not None and start_target - cd >= 8, (start_target, cd))
print("  measured: card", cd, "MPD", round(dd, 1) if dd else None, "start", start_target, "ms")
# the player rebuffers: it suddenly plays 200 ms later; the card catches up at once
with open(MPD_LOG + ".jump", "w") as f:
    f.write("200")
def caught_up():
    time.sleep(0.3)
    now = time.time()
    cd, _ = card_delay(g)
    m = measured(g, MPD)
    rec = json.load(open(MPD_LOG))["streams"][-1]
    dd = device_delay(rec["zero_unix"], MPD_PPM, m["stream_start_unix_ms"], m["corrections_ms"], now)
    return (cd, dd) if m and m["jumps"] >= 1 and cd is not None and abs(cd - dd) < 5 else None
r = wait(caught_up, 10)
check("player rebuffered (200 ms): the card catches up within a few seconds", r is not None, (card_delay(g)[0], measured(g, MPD)))
print("  measured: after the jump card", r and r[0], "MPD", r and round(r[1], 1), "ms")
with open(MPD_LOG + ".jump", "w") as f:
    f.write("200")
api(f"/api/zones/{g}/control", {"action": "stop"})
check("stop: the card gets nothing more", wait(lambda: (lambda n: (time.sleep(1), len(card.chunks) == n)[1])(len(card.chunks)), 5))
call("POST", f"/api/outputs/{C}/volume", {"volume": 100})

# ---- phase 5 with two devices: MPD, Sonos and the card start together
api(f"/api/zones/{g}/group", {"zones": [zone_of(SONOS)]})
g = zone_of(C)
check("MPD, Sonos and the card in one group", g == zone_of(MPD) == zone_of(SONOS))
n0 = len(card.chunks)
t_cmd = time.time()
api(f"/api/zones/{g}/queue", {"album_id": album["id"], "mode": "replace"})
cs = wait(lambda: card_first_sound(card, n0), 15)
check("music starts within 10 s (measuring on silence first)", cs and cs - t_cmd < 10, round(cs - t_cmd, 2) if cs else None)
print("  measured: start after", round(cs - t_cmd, 2) if cs else None, "s")
ms_, ss = wait(lambda: mpd_first_sound(), 5), wait(lambda: sonos_first_sound(), 5)
check("card and Sonos together (within 30 ms)", cs and ss and abs(cs - ss) < 0.030, round((cs - ss) * 1000, 1) if cs and ss else (cs, ss))
check("card and MPD together (within 10 ms)", cs and ms_ and abs(cs - ms_) < 0.010, round((cs - ms_) * 1000, 1) if cs and ms_ else (cs, ms_))
print("  measured: card − Sonos", round((cs - ss) * 1000, 1) if cs and ss else None, "ms, card − MPD", round((cs - ms_) * 1000, 1) if cs and ms_ else None, "ms")
zg = next(x for x in api("/api/zones") if x["id"] == g)
check("everyone at the Sonos's delay", zg.get("measured_sync") and zg["measured_sync"]["target_ms"] > 1500, zg.get("measured_sync"))
check("the Sonos is the reference", zg["measured_sync"].get("reference") == SONOS, zg["measured_sync"].get("reference"))
# phase 6: 45 s later card, Sonos and MPD are still together
time.sleep(max(0, 45 - (time.time() - cs)) + 1.2)
now = time.time()
cd, ms = card_delay(g)
sm, mm = measured(g, SONOS), measured(g, MPD)
zs_ = [e for e in json.load(open(SONOS_LOG))["events"] if e["ev"] == "zero" and e["who"] == "B"][-1]["zero_unix"]
rec = json.load(open(MPD_LOG))["streams"][-1]
sd = device_delay(zs_, SONOS_PPM, sm["stream_start_unix_ms"], sm["corrections_ms"], now) if sm else None
md = device_delay(rec["zero_unix"], MPD_PPM, mm["stream_start_unix_ms"], mm["corrections_ms"], now) if mm else None
check("after 45 s: card and Sonos together (within 15 ms)", cd is not None and sd is not None and abs(cd - sd) < 15, (cd, sd))
check("…card and MPD together (within 10 ms)", cd is not None and md is not None and abs(cd - md) < 10, (cd, md))
check("…the MPD's stream was corrected beyond the start padding", mm and abs(mm["corrections_ms"] - 1598) > 0 and mm["corrections_ms"] > 1000, mm and mm["corrections_ms"])
print("  measured: card", cd, "Sonos", round(sd, 1) if sd else None, "MPD", round(md, 1) if md else None, "MPD corrections", mm and mm["corrections_ms"], "ms")
api(f"/api/zones/{g}/control", {"action": "stop"})

# ---- phase 7: the MPD calibrated (45 ms after its position); the card follows what is heard
api(f"/api/zones/{g}/ungroup", {})
wait(lambda: zone_of(MPD) not in (zone_of(C), zone_of(SONOS)))
for oid in (MPD, C, SONOS):
    api(f"/api/zones/{zone_of(oid)}/control", {"action": "stop"})
wait(lambda: next(x for x in api("/api/zones") if x["id"] == zone_of(MPD))["state"] != "playing")
try:
    sig = api(f"/api/outputs/{MPD}/calibration", {})
except urllib.error.HTTPError as e:
    print("calibration refused:", e.code, e.read()[:300], [(z["id"], z["state"], [o["id"] for o in z["outputs"]]) for z in api("/api/zones")])
    raise
m = wait(lambda: (lambda e: e if e and e["samples"] >= 3 else None)(measured(zone_of(MPD), MPD)), 10)
rec = json.load(open(MPD_LOG))["streams"][-1]
onsets = [sig["starts_at"] + int((rec["zero_unix"] * 1000 + off + 45 - m["stream_start_unix_ms"]) * 1e6) for off in sig["offsets_ms"]]
res = api(f"/api/outputs/{MPD}/calibration/result", {"starts_at": sig["starts_at"], "onsets": onsets})
check("MPD calibrated: 45 ms after its reported position", abs(res["latency_ms"] - 45) <= 3 and res["basis"] == "position", res)
time.sleep(1)
api(f"/api/zones/{zone_of(C)}/group", {"zones": [zone_of(MPD)]})
g = zone_of(C)
n0 = len(card.chunks)
api(f"/api/zones/{g}/queue", {"album_id": album["id"], "mode": "replace"})
cs = wait(lambda: card_first_sound(card, n0), 12)
ms_ = wait(lambda: mpd_first_sound(), 5)
heard = ms_ + res["latency_ms"] / 1000 if ms_ else None
check("the card sounds together with the player's sound card (within 10 ms)", cs and heard and abs(cs - heard) < 0.010, round((cs - heard) * 1000, 1) if cs and heard else (cs, heard))
print("  measured: card − MPD heard", round((cs - heard) * 1000, 1) if cs and heard else None, "ms")
api(f"/api/zones/{g}/control", {"action": "stop"})
call("DELETE", f"/api/outputs/{MPD}/calibration")
fb.close()

print(json.dumps({"failures": fail, "ok": ok}, separators=(",", ":")))
