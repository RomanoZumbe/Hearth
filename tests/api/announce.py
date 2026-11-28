"""Announcements (Home Assistant plan, phase 4): the music ducks or pauses, the announcement
plays on top or alone and the music comes back; idle and grouped zones; the volume cap; refused
addresses and files. Levels are read from the virtual outputs (HEARTH_TEST_LEVELS=1), so all
of it is measured digitally and nothing is ever heard."""
import io, json, math, os, struct, sys, threading, time, urllib.error, urllib.request
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

B = os.environ.get("HEARTH_URL", "http://127.0.0.1:9350")
ok = fail = 0


def check(name, cond, info=""):
    global ok, fail
    ok, fail = (ok + 1, fail) if cond else (ok, fail + 1)
    print("PASS" if cond else "FAIL", name, "" if cond else info, flush=True)


def api(path, body=None, method=None):
    r = urllib.request.Request(B + path, data=json.dumps(body).encode() if body is not None else None, headers={"content-type": "application/json"}, method=method)
    with urllib.request.urlopen(r, timeout=30) as res:
        t = res.read()
        return json.loads(t) if t else None


def status_of(path, body):
    try:
        api(path, body)
        return 200
    except urllib.error.HTTPError as e:
        return e.code


def wait(cond, t=10):
    end = time.time() + t
    while time.time() < end:
        v = cond()
        if v:
            return v
        time.sleep(0.1)
    return cond()


# ---- files to announce, served from this machine (a local address, so allowed)
def wav(seconds, freq=0.0, amp=0.5, rate=16000):
    n = int(seconds * rate)
    data = b"".join(struct.pack("<h", int(amp * 32767 * math.sin(2 * math.pi * freq * i / rate)) if freq else 0) for i in range(n))
    return b"RIFF" + struct.pack("<I", 36 + len(data)) + b"WAVEfmt " + struct.pack("<IHHIIHH", 16, 1, 1, rate, rate * 2, 2, 16) + b"data" + struct.pack("<I", len(data)) + data


FILES = {
    "/silence.wav": wav(2.0),
    "/tone.wav": wav(1.5, 1000, 0.5),
    "/short.wav": wav(0.6, 500, 0.5),
    "/long.wav": wav(301, rate=8000),
    "/junk.mp3": b"this is not audio" * 100,
}
BIG = 11 << 20


class H(BaseHTTPRequestHandler):
    def log_message(self, *a): pass

    def do_GET(self):
        if self.path == "/big.wav":
            self.send_response(200); self.send_header("content-type", "audio/wav"); self.send_header("content-length", str(BIG)); self.end_headers()
            try:
                self.wfile.write(b"\0" * BIG)
            except OSError:
                pass
            return
        body = FILES.get(self.path)
        if body is None:
            self.send_response(404); self.end_headers(); return
        self.send_response(200)
        self.send_header("content-type", "audio/mpeg" if self.path.endswith(".mp3") else "audio/wav")
        self.send_header("content-length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)


srv = ThreadingHTTPServer(("127.0.0.1", 0), H)
threading.Thread(target=srv.serve_forever, daemon=True).start()
F = f"http://127.0.0.1:{srv.server_address[1]}"

# ---- the speakers
outs = sorted([o for o in api("/api/outputs") if o["kind"] == "null"], key=lambda o: o["id"])
A, Bo = outs[0]["id"], outs[1]["id"]
zone_of = lambda oid: next(z for z in api("/api/zones") if any(o["id"] == oid for o in z["outputs"]))
for o in (A, Bo):
    api(f"/api/outputs/{o}/volume", {"volume": 100})
album = next(a for a in api("/api/albums") if a["title"] == "Long Tones")


def levels(oid):
    return api(f"/api/test/levels/{oid}")["levels"]


def now_ms():
    return time.time() * 1000


def window(lv, t0, t1):
    """Peaks with play times between t0 and t1 (ms relative to the moment `lv` was read)."""
    return [p for t, p in lv if t0 <= t <= t1]


def announce(zone_id, path, **kw):
    """Ask for an announcement; its start as the zone reports it (a playing zone starts it after
    the music it has already handed to its outputs)."""
    r = api(f"/api/zones/{zone_id}/announce", {"url": F + path, **kw})
    at = now_ms()
    info = wait(lambda: next((z.get("announcing") for z in api("/api/zones") if z["id"] == zone_id), None), 2)
    if info:
        r = {**r, "asked_ms": r["starts_at_ms"], "starts_at_ms": info["start_ms"]}
    return r, at


def heard(oid, r, asked_at, pad=250):
    """After it's over: (peaks while it played, peaks shortly after, peaks shortly before)."""
    end = r["starts_at_ms"] + r["duration_ms"]
    time.sleep(max(0, (end + 1600 - now_ms()) / 1000))
    lv = levels(oid)
    read = now_ms()
    s, e = r["starts_at_ms"] - read, end - read
    return window(lv, s + pad, e - pad), window(lv, e + 400, e + 1200), window(lv, s - 900, s - 300)


# ---- music playing: its level
za = zone_of(A)
api(f"/api/zones/{za['id']}/queue", {"album_id": album["id"], "mode": "replace"})
check("music plays", wait(lambda: zone_of(A)["state"] == "playing", 10))
time.sleep(1.5)
P = max(p for t, p in levels(A) if -1000 < t < 0)
check("the music's level is measured", 0.05 < P <= 1.0, P)

# ---- duck: a silent announcement shows the ducking alone
r, at = announce(za["id"], "/silence.wav")
check("announce: accepted, starts shortly, says how long", r["mode"] == "duck" and 0 < r["asked_ms"] - at < 1500 and 0 <= r["starts_at_ms"] - at < 3000 and 1900 <= r["duration_ms"] <= 2100, r)
check("…the zone says it's announcing", wait(lambda: zone_of(A).get("announcing"), 3), zone_of(A).get("announcing"))
during, after, before = heard(A, r, at)
check("duck: the music drops by 20 dB while it plays", during and all(abs(p - P * 0.1) < P * 0.04 for p in during), (P, during[:5], during[-5:]))
check("…and comes back afterwards", after and min(after) > P * 0.9, after[:5])
check("…untouched before", before and min(before) > P * 0.9, before[:5])
check("…the zone no longer says it's announcing", wait(lambda: not zone_of(A).get("announcing"), 3))

# ---- duck with sound, at the volume cap (announce_max_volume = 60 by default)
r, at = announce(za["id"], "/tone.wav", volume=100)
during, after, _ = heard(A, r, at)
cap = 0.5 * 10 ** ((0.60 - 1) * 3)  # the tone's 0.5 at volume 60 on the slider's curve
check("duck + sound: the announcement on top of the ducked music, capped at volume 60", during and abs(max(during) - (P * 0.1 + cap)) < 0.012, (max(during) if during else None, P * 0.1 + cap))
check("…music back afterwards", after and min(after) > P * 0.9, after[:5])

# ---- pause mode: the music stops, the announcement plays alone, the music goes on
pos0 = zone_of(A)["position_ms"]
r, at = announce(za["id"], "/tone.wav", mode="pause", volume=50)
check("pause: the zone pauses for it", wait(lambda: zone_of(A)["state"] == "paused", 3), zone_of(A)["state"])
during, after, _ = heard(A, r, at)
alone = 0.5 * 10 ** ((0.50 - 1) * 3)
check("…the announcement alone, at volume 50", during and abs(max(during) - alone) < 0.004, (max(during) if during else None, alone))
check("…then the music plays on", wait(lambda: zone_of(A)["state"] == "playing", 5), zone_of(A)["state"])
pos1 = zone_of(A)["position_ms"]
check("…from about where it was", 0 <= pos1 - pos0 < 6000, (pos0, pos1))
time.sleep(1)
check("…at its level", max(p for t, p in levels(A) if -800 < t < 0) > P * 0.9)

# ---- an idle zone: the announcement alone; nothing is queued, nothing counted
zb = zone_of(Bo)
check("zone B is idle", zb["state"] in ("stopped", "paused") and not zb["queue"], zb["state"])
def plays_count(oid):
    v = api(f"/api/plays?limit=500&output={oid}")
    return len(v if isinstance(v, list) else v.get("plays", v.get("items", [])))


plays_before = plays_count(Bo)
r, at = announce(zb["id"], "/tone.wav", volume=50)
check("idle: accepted", r["duration_ms"] >= 1400, r)
during, after, before = heard(Bo, r, at)
check("idle: the announcement plays at volume 50", during and abs(max(during) - alone) < 0.004, (max(during) if during else None, alone))
check("…silence after it", not after or max(after) < 0.001, after[:5])
zb = zone_of(Bo)
check("…the zone stays idle with an empty queue, no longer announcing", zb["state"] in ("stopped", "paused") and not zb["queue"] and not zb.get("announcing"), (zb["state"], len(zb["queue"]), zb.get("announcing")))
check("…and it isn't counted as a play", plays_count(Bo) == plays_before)

# ---- two in a row: the second waits for the first
r1, at = announce(zb["id"], "/short.wav", volume=50)
r2, _ = announce(zb["id"], "/tone.wav", volume=50)
check("queued: the second waits", wait(lambda: (zone_of(Bo).get("announcing") or {}).get("pending") == 1, 2), zone_of(Bo).get("announcing"))
# wait for both: the second starts after the first ended
time.sleep((r1["duration_ms"] + r2["duration_ms"]) / 1000 + 2.5)
lv = levels(Bo)
loud = [t for t, p in lv if p > alone * 0.5]
read = now_ms()
first_end = r1["starts_at_ms"] + r1["duration_ms"] - read
check("…both played, one after the other", loud and max(loud) - min(loud) > r1["duration_ms"] + r2["duration_ms"] - 400 and any(t > first_end + 200 for t in loud), (min(loud) if loud else None, max(loud) if loud else None, first_end))

# ---- grouped: both speakers at the same moment
api(f"/api/zones/{zone_of(A)['id']}/group", {"zones": [zone_of(Bo)["id"]]})
g = wait(lambda: (lambda z: z if len(z["outputs"]) == 2 else None)(zone_of(A)), 5)
check("grouped", g)
time.sleep(1.5)
r, at = announce(g["id"], "/tone.wav", volume=50)
time.sleep((r["starts_at_ms"] + r["duration_ms"] - now_ms()) / 1000 + 1.5)
read = now_ms()
s = r["starts_at_ms"] - read
starts = []
for oid in (A, Bo):
    lv = levels(oid)
    base = sorted(p for t, p in lv if s - 1000 < t < s - 300)
    level0 = base[len(base) // 2] if base else 0
    rise = next((t for t, p in lv if t > s - 300 and p > level0 * 0.1 + alone * 0.5), None)
    starts.append(rise)
check("grouped: the announcement starts together on both speakers (within 30 ms)", None not in starts and abs(starts[0] - starts[1]) <= 30, starts)
api(f"/api/zones/{g['id']}/ungroup", {})
wait(lambda: zone_of(A)["id"] != zone_of(Bo)["id"], 5)

# ---- two zones asked a moment apart share the start (Home Assistant asks each speaker)
api(f"/api/zones/{zone_of(A)['id']}/control", {"action": "stop"})
za_id, zb_id = zone_of(A)["id"], zone_of(Bo)["id"]
ra = api(f"/api/zones/{za_id}/announce", {"url": F + "/short.wav", "volume": 40})
rb = api(f"/api/zones/{zb_id}/announce", {"url": F + "/short.wav", "volume": 40})
check("two zones, same announcement: asked for the same start", abs(ra["starts_at_ms"] - rb["starts_at_ms"]) <= 2, (ra, rb))
time.sleep(3)

# ---- refused
z = zone_of(Bo)["id"]
check("refused: not http(s)", status_of(f"/api/zones/{z}/announce", {"url": "ftp://127.0.0.1/a.wav"}) == 400)
check("refused: an address outside the local network", status_of(f"/api/zones/{z}/announce", {"url": "http://8.8.8.8/a.wav"}) == 403)
check("refused: larger than 10 MB", status_of(f"/api/zones/{z}/announce", {"url": F + "/big.wav"}) == 413)
check("refused: longer than 5 minutes", status_of(f"/api/zones/{z}/announce", {"url": F + "/long.wav"}) == 422)
check("refused: not audio", status_of(f"/api/zones/{z}/announce", {"url": F + "/junk.mp3"}) == 422)
check("refused: not found there", status_of(f"/api/zones/{z}/announce", {"url": F + "/missing.wav"}) == 502)
check("refused: no such zone", status_of("/api/zones/nope/announce", {"url": F + "/tone.wav"}) == 404)

# ---- the zone's settings: duck depth, chime
st = api(f"/api/zones/{z}/announce/settings")
check("settings: defaults", st["settings"] == {"mode": "duck", "duck_db": -20.0, "chime": False, "volume": None} and st["max_volume"] == 60, st)
st = api(f"/api/zones/{z}/announce/settings", {"mode": "duck", "duck_db": -6, "chime": True, "volume": 30}, "PUT")
check("settings: saved", st["settings"] == {"mode": "duck", "duck_db": -6.0, "chime": True, "volume": 30}, st)
r, _ = announce(z, "/short.wav")
check("…the chime comes first (longer than the file)", r["duration_ms"] > 1500, r)
api(f"/api/zones/{z}/announce/settings", {"mode": "duck", "duck_db": -20, "chime": False, "volume": None}, "PUT")
time.sleep(r["duration_ms"] / 1000 + 1.5)

print(json.dumps({"ok": ok, "fail": fail}))
