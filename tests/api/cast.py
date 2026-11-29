"""Google Cast output against tests/fakes/fake_cast.py: discovery from cast_devices, volume,
playback (LAUNCH + LOAD of a live WAV stream), pause/stop, heartbeat."""
import json, os, time, urllib.error, urllib.request

B = os.environ.get("HEARTH_URL", "http://127.0.0.1:9350")
FAKE = "http://127.0.0.1:18010/"
ok = fail = 0


def check(name, cond, info=""):
    global ok, fail
    ok, fail = (ok + 1, fail) if cond else (ok, fail + 1)
    print("PASS" if cond else "FAIL", name, "" if cond else info)


def api(path, body=None):
    r = urllib.request.Request(B + path, data=json.dumps(body).encode() if body is not None else None,
                               headers={"content-type": "application/json"})
    with urllib.request.urlopen(r, timeout=15) as res:
        t = res.read()
        return json.loads(t) if t else None


fake = lambda: json.load(urllib.request.urlopen(FAKE, timeout=5))


def wait(cond, secs=10):
    end = time.time() + secs
    while time.time() < end:
        v = cond()
        if v:
            return v
        time.sleep(0.2)
    return cond()


out = wait(lambda: next((o for o in api("/api/outputs") if o["kind"] == "cast"), None))
check("Cast device registered", out is not None)
check("named and stable id", out and out["name"] == "127.0.0.1:18009" and out["id"] == "cast-12700118009", out)
check("device volume read at discovery", out and out["volume"] == 42, out and out["volume"])
zone = next(z for z in api("/api/zones") if any(o["id"] == out["id"] for o in z["outputs"]))["id"]
check("not playing before asked", fake()["launches"] == 0 and not fake()["loads"])

api(f"/api/zones/{zone}/queue", {"album_id": 1, "mode": "replace"})
f = wait(lambda: (lambda s: s if s["loads"] and s["wav_header"] else None)(fake()))
check("media receiver launched", f and f["launches"] == 1, f)
m = f["loads"][0] if f else {}
check("LOAD of a live WAV stream", m.get("contentType") == "audio/wav" and m.get("streamType") == "LIVE" and "/stream/" in m.get("contentId", ""), m)
check("stream format 2 ch / 16-bit, at most 48 kHz", f and f["wav_header"]["channels"] == 2 and f["wav_header"]["bits"] == 16 and f["wav_header"]["rate"] in (44100, 48000), f and f["wav_header"])
# once audio flows (the device may start pulling a moment after the LOAD), measure two seconds
wait(lambda: fake()["bytes"] > 0)
b1 = fake()["bytes"]; time.sleep(2); b2 = fake()["bytes"]
check("audio flows (~180 kB/s)", 250_000 < b2 - b1 < 500_000, b2 - b1)
z = api(f"/api/zones/{zone}")
check("zone playing", z["state"] == "playing", z["state"])

api(f"/api/outputs/{out['id']}/volume", {"volume": 70})
check("volume sent to device", wait(lambda: abs(fake()["volume"] - 0.70) < 1e-6, 5), fake()["volume"])
api(f"/api/outputs/{out['id']}/volume", {"muted": True})
check("mute sent to device", wait(lambda: fake()["muted"] is True, 5))
api(f"/api/outputs/{out['id']}/volume", {"muted": False})

api(f"/api/zones/{zone}/control", {"action": "pause"})
check("pause stops the device", wait(lambda: fake()["stops"] >= 1, 5), fake()["stops"])
api(f"/api/zones/{zone}/control", {"action": "play"})
f = wait(lambda: (lambda s: s if len(s["loads"]) >= 2 else None)(fake()), 8)
check("resume loads a new stream, app reused", f and f["launches"] == 1 and f["loads"][1]["contentId"] != f["loads"][0]["contentId"], f and (f["launches"], len(f["loads"])))
api(f"/api/zones/{zone}/control", {"action": "stop"})
time.sleep(7)
f = fake()
check("one connection kept, heartbeat sent", f["connections"] == 2 and f["pings"] >= 1, (f["connections"], f["pings"]))  # 1 = discovery
print(json.dumps({"ok": ok, "fail": fail}))
