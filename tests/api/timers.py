"""Sleep timer (fade-out, end of track, cancel) and alarms (test button, scheduler, grouping,
volume, fade-in). argv: fake MPD log."""
import datetime, json, math, os, sys, time, urllib.request

B = os.environ.get("HEARTH_URL", "http://127.0.0.1:9350")
LOG = sys.argv[1]
ok = fail = 0


def check(name, cond, info=""):
    global ok, fail
    if cond:
        ok += 1
        print("PASS", name)
    else:
        fail += 1
        print("FAIL", name, info)


def api(path, body=None, method=None):
    r = urllib.request.Request(B + path, data=json.dumps(body).encode() if body is not None else None,
                               method=method or ("POST" if body is not None else "GET"), headers={"content-type": "application/json"})
    t = urllib.request.urlopen(r, timeout=15).read()
    return json.loads(t) if t else None


def level():
    s = {}
    for _ in range(40):  # the fake rewrites its state file; a read can catch it half-written
        try:
            s = json.load(open(LOG))["streams"][-1]
            break
        except (ValueError, IndexError, KeyError, OSError):
            time.sleep(0.05)
    return 20 * math.log10(s["recent"] / 2 ** 23) if s.get("recent") else -120


def wait(fn, t=10):
    end = time.time() + t
    while time.time() < end:
        v = fn()
        if v:
            return v
        time.sleep(0.3)


outs = api("/api/outputs")
mpd = next(o for o in outs if o["kind"] == "mpd")
nul = next(o for o in outs if o["kind"] == "null")
long_album = next(a for a in api("/api/albums") if a["title"] == "Long Tones")
short_album = next(a for a in api("/api/albums") if a["title"] == "First Light")
zone = lambda oid: next(z for z in api("/api/zones") if any(o["id"] == oid for o in z["outputs"]))

# ---- sleep timer: fade out, then pause
mz = zone(mpd["id"])["id"]
api(f"/api/zones/{mz}/queue", {"album_id": long_album["id"], "mode": "replace"})
time.sleep(3)
full = level()
snap = api(f"/api/zones/{mz}/sleep", {"seconds": 2})
check("sleep timer set", snap["sleep"] and snap["sleep"]["until_ms"] > 0, snap.get("sleep"))
time.sleep(8)  # 2 s until the fade, 6 s into the 10 s fade
mid = level()
check("fading out", mid < full - 6, (round(full, 1), round(mid, 1)))
# The fade is decoded ~8 s ahead (network buffer); the pause waits until it has been heard.
check("paused after the fade", wait(lambda: zone(mpd["id"])["state"] == "paused", 22), zone(mpd["id"])["state"])
check("timer cleared", zone(mpd["id"])["sleep"] is None)
# ---- end of track (4 s tracks)
nz = zone(nul["id"])["id"]
api(f"/api/zones/{nz}/queue", {"album_id": short_album["id"], "mode": "replace"})
time.sleep(1)
api(f"/api/zones/{nz}/sleep", {"end_of_track": True})
check("pauses at the end of the track", wait(lambda: zone(nul["id"])["state"] == "paused", 8), zone(nul["id"])["state"])
z = zone(nul["id"])
check("stopped at the next track's start", z["index"] == 1 and z["position_ms"] < 1500, (z["index"], z["position_ms"]))
# ---- cancel
api(f"/api/zones/{nz}/sleep", {"seconds": 30})
check("cancel", api(f"/api/zones/{nz}/sleep", {})["sleep"] is None)

# ---- alarm via the test button: groups the speakers, sets the volume, fades in
alarm = api("/api/alarms", {"time": "06:45", "days": [1, 2, 3, 4, 5], "outputs": [mpd["id"], nul["id"]],
                            "source": {"kind": "album", "id": long_album["id"]}, "volume": 35, "fade_s": 6})
check("alarm saved", alarm["id"] and alarm["days"] == [1, 2, 3, 4, 5] and len(api("/api/alarms")) == 1, alarm)
api(f"/api/alarms/{alarm['id']}/test", {})
time.sleep(1.5)
z = zone(mpd["id"])
check("alarm grouped the speakers and plays", len(z["outputs"]) == 2 and z["state"] == "playing", (len(z["outputs"]), z["state"]))
check("alarm volume", all(o["volume"] == 35 for o in z["outputs"]), [o["volume"] for o in z["outputs"]])
# The stream reaches the player well ahead of play time (network buffer), so judge the fade
# by the stream itself: quiet at its start, full after the 6 s fade.
time.sleep(5)


def stream_level(a, b):
    peaks = [p for t, p in json.load(open(LOG))["streams"][-1].get("peaks", []) if a <= t < b]
    return 20 * math.log10(max(peaks) / 2 ** 23) if peaks and max(peaks) else -120


early, late = stream_level(0.2, 0.8), stream_level(5.5, 6.5)
check("fades in", late > early + 6, (round(early, 1), round(late, 1)))
api(f"/api/zones/{z['id']}/control", {"action": "stop"})
api(f"/api/zones/{z['id']}/ungroup", {})
time.sleep(0.5)

# ---- the scheduler fires an alarm due this minute, once
now = datetime.datetime.now()
if now.second > 50:  # don't straddle a minute boundary
    time.sleep(62 - now.second)
    now = datetime.datetime.now()
due = api("/api/alarms", {"time": now.strftime("%H:%M"), "days": [now.isoweekday()], "outputs": [nul["id"]],
                          "source": {"kind": "album", "id": short_album["id"]}, "volume": 20, "fade_s": 0})
check("scheduler fires the alarm", wait(lambda: zone(nul["id"])["state"] == "playing", 10), zone(nul["id"])["state"])
fired = next(a for a in api("/api/alarms") if a["id"] == due["id"])
check("fires once per day", fired["last_fired"] == now.strftime("%Y-%m-%d"), fired.get("last_fired"))
api(f"/api/zones/{zone(nul['id'])['id']}/control", {"action": "stop"})
for a in api("/api/alarms"):
    api(f"/api/alarms/{a['id']}", method="DELETE")
check("alarms deleted", api("/api/alarms") == [])
print(json.dumps({"ok": ok, "fail": fail}))
