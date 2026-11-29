import json, sys, time, urllib.request, subprocess
B = __import__("os").environ.get("HEARTH_URL", "http://127.0.0.1:9350"); LOG = sys.argv[1]; S = sys.argv[2]
ok = fail = 0
def check(name, cond, info=""):
    global ok, fail
    if cond: ok += 1; print("PASS", name)
    else: fail += 1; print("FAIL", name, info)
def api(path, body=None, method=None):
    req = urllib.request.Request(B + path, data=json.dumps(body).encode() if body is not None else None, method=method or ("POST" if body is not None else "GET"), headers={"content-type": "application/json"})
    r = urllib.request.urlopen(req, timeout=10); t = r.read()
    return json.loads(t) if t else None
def fake(): return json.load(open(LOG))
# (the fake rounds its times to the millisecond: an event right after `since` may read as a hair before)
def evs(kind, since=0): return [e for e in fake()["events"] if e["ev"] == kind and e["t"] >= since - 0.002]
def wait(cond, timeout=10):
    end = time.time() + timeout
    while time.time() < end:
        try:
            v = cond()
            if v: return v
        except Exception: pass
        time.sleep(0.3)
    return None
mpd = wait(lambda: [o for o in api("/api/outputs") if o["kind"] == "mpd"], 15)
check("mpd output registered", mpd, api("/api/outputs"))
o = mpd[0]; oid = o["id"]
check("id/name/model", (oid, o["name"], o["model"], o["volume"]) == ("mpd:127.0.0.1-16600", "127.0.0.1", "FakeDAC · MPD 0.22.4", 40), o)
zone = next(z for z in api("/api/zones") if any(x["id"] == oid for x in z["outputs"]))
zid = zone["id"]
t0 = time.time()
api(f"/api/outputs/{oid}/volume", {"volume": 15})
check("setvol 15", wait(lambda: any(e["v"] == 15 for e in evs("setvol", t0))))
t1 = time.time(); api(f"/api/outputs/{oid}/volume", {"muted": True})
check("mute -> setvol 0", wait(lambda: any(e["v"] == 0 for e in evs("setvol", t1))))
t1 = time.time(); api(f"/api/outputs/{oid}/volume", {"muted": False})
check("unmute -> setvol 15", wait(lambda: any(e["v"] == 15 for e in evs("setvol", t1))))
check("fake volume is 15 (silent fake anyway)", fake()["volume"] == 15)
albums = api("/api/albums"); alb = albums[0] if isinstance(albums, list) else albums["albums"][0]
t2 = time.time(); api(f"/api/zones/{zid}/queue", {"album_id": alb["id"], "mode": "replace"})
check("addid + playid", wait(lambda: evs("addid", t2) and evs("playid", t2)))
st = wait(lambda: (lambda s: s if s.get("bytes", 0) > 100000 else None)(fake()["streams"][-1]), 10)
check("MPD pulls WAV stream", st, fake()["streams"][-1:] )
if st:
    check("24-bit stereo wav, audio/wav", st["fmt"][1:] == [24, 2] and st["ctype"] == "audio/wav", st)
    check("stream has signal", st.get("peak", 0) > 1000, st.get("peak"))
    # First a burst that fills the device's buffer (network_buffer_ms), then real time.
    time.sleep(2.5)
    b1 = fake()["streams"][-1]["bytes"]
    check("sent ahead to fill the device buffer", b1 / (st["fmt"][0] * 6) > 6, b1 / (st["fmt"][0] * 6))
    time.sleep(2); b2 = fake()["streams"][-1]["bytes"]
    rate = (b2 - b1) / 2 / (st["fmt"][0] * 6)
    check("then paced at ~real time", 0.7 < rate < 1.5, rate)
url1 = fake()["streams"][-1]["url"]
t3 = time.time(); api(f"/api/zones/{zid}/control", {"action": "seek", "position_ms": 20000})
check("seek: new stream", wait(lambda: evs("playid", t3) and fake()["streams"][-1]["url"] != url1))
check("seek: old entry deleted", wait(lambda: evs("deleteid", t3)))
check("queue holds only Hearth's entry", wait(lambda: len(fake()["queue"]) == 1), fake()["queue"])
t4 = time.time(); api(f"/api/zones/{zid}/control", {"action": "pause"})
check("pause: stop + deleteid", wait(lambda: evs("stop", t4) and evs("deleteid", t4)))
check("pause: queue empty, state stop", wait(lambda: not fake()["queue"] and fake()["state"] == "stop"))
z = api(f"/api/zones/{zid}"); check("zone paused", z["state"] in ("paused", "stopped"), z["state"])
t5 = time.time(); api(f"/api/zones/{zid}/control", {"action": "play"})
check("resume: new stream", wait(lambda: evs("playid", t5)))
t6 = time.time(); api(f"/api/zones/{zid}/control", {"action": "next"})
check("next: new stream", wait(lambda: evs("playid", t6)))
# group with the null output
nullo = next(o for o in api("/api/outputs") if o["kind"] == "null")
g = api(f"/api/zones/{zid}/group", {"outputs": [nullo["id"]]})
check("grouped with virtual output", len(g["outputs"]) == 2, g)
check("group flagged not in sync", g.get("in_sync") is False, g.get("in_sync"))
t7 = time.time(); api(f"/api/zones/{g['id']}/control", {"action": "stop"})
check("stop: MPD stopped", wait(lambda: evs("stop", t7) and fake()["state"] == "stop"))
print(json.dumps({"ok": ok, "fail": fail}))
