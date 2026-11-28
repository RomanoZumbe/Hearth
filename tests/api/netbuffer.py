"""Network speakers (UPnP/Sonos-like) get audio well ahead of real time, so their own buffer
can ride out Wi-Fi stalls. Uses tests/fakes/fake_renderer.py (device buffer model, /stall).
argv: fake renderer state file, expected buffer seconds."""
import json, os, sys, time, urllib.request

B = os.environ.get("HEARTH_URL", "http://127.0.0.1:9350")
STATE, WANT = sys.argv[1], float(sys.argv[2])
ok = fail = 0


def check(name, cond, info=""):
    global ok, fail
    ok, fail = (ok + 1, fail) if cond else (ok, fail + 1)
    print("PASS" if cond else "FAIL", name, "" if cond else info, flush=True)


def api(path, body=None):
    r = urllib.request.Request(B + path, data=json.dumps(body).encode() if body is not None else None, headers={"content-type": "application/json"})
    with urllib.request.urlopen(r, timeout=10) as res:
        t = res.read()
        return json.loads(t) if t else None


fake = lambda: json.load(open(STATE))
buf = lambda: fake().get("buffer", {})
events = lambda: [e["ev"] for e in fake()["events"]]


def wait(cond, t):
    end = time.time() + t
    while time.time() < end:
        if cond():
            return True
        time.sleep(0.2)
    return cond()


out = None
wait(lambda: any(o["kind"] == "upnp" for o in api("/api/outputs")), 15)
out = next(o for o in api("/api/outputs") if o["kind"] == "upnp")
zone = out["zone_id"]
album = next(a for a in api("/api/albums") if a["title"] == "Long Tones")
api(f"/api/zones/{zone}/queue", {"album_id": album["id"], "mode": "replace"})
check("renderer opened the stream", wait(lambda: "stream_open" in events(), 10), events())
time.sleep(5)
b = buf()
ahead = b["received_secs"] - b["since_open"]
check(f"audio arrives ahead of real time (~{WANT:g} s)", ahead >= WANT * 0.7, b)
check("position still follows real time", abs(api(f"/api/zones/{zone}")["position_ms"] / 1000 - b["since_open"]) < 2.5, (api(f"/api/zones/{zone}")["position_ms"], b))

# a Wi-Fi stall shorter than the buffer: no dropout
urllib.request.urlopen("http://127.0.0.1:18400/stall?secs=3").read()
time.sleep(7)
b = buf()
check("3 s stall rides out without an underrun", b["underruns"] == 0 and b["min_buffer"] > 0, b)
check("buffer refills after the stall", b["received_secs"] - b["since_open"] >= WANT * 0.7, b)

# pause stops at once (buffered audio is dropped, not played out)
t0 = time.time()
api(f"/api/zones/{zone}/control", {"action": "pause"})
check("pause stops the device promptly", wait(lambda: events().count("stop") >= 1, 3) and time.time() - t0 < 3, events()[-4:])
paused_pos = api(f"/api/zones/{zone}")["position_ms"]
api(f"/api/zones/{zone}/control", {"action": "play"})
check("resume starts a new stream near the paused position", wait(lambda: events().count("stream_open") >= 2, 8)
      and abs(api(f"/api/zones/{zone}")["position_ms"] - paused_pos) < 4000, api(f"/api/zones/{zone}")["position_ms"])

# sleep timer: the 10 s fade is decoded ahead, but the pause waits until it has been heard
time.sleep(3)
stops_before = events().count("stop")
api(f"/api/zones/{zone}/sleep", {"seconds": 1})
t_fire = time.time() + 1.5  # timer checks once a second
time.sleep(13)
check("not cut off early: still playing while the fade is heard", api(f"/api/zones/{zone}")["state"] == "playing" and events().count("stop") == stops_before)
check("pauses once the fade has played", wait(lambda: api(f"/api/zones/{zone}")["state"] == "paused", WANT + 12), api(f"/api/zones/{zone}")["state"])
print(f"  fade + pause took {time.time() - t_fire:.1f} s after the timer fired", flush=True)
# the end of the queue is decoded early; commands must still work meanwhile
def near_end():
    api(f"/api/zones/{zone}/queue", {"album_id": album["id"], "mode": "replace", "start": 2})
    time.sleep(1.5)
    api(f"/api/zones/{zone}/control", {"action": "seek", "position_ms": 85_000})
    time.sleep(1.5)
near_end()
stops = events().count("stop")
t0 = time.time()
api(f"/api/zones/{zone}/control", {"action": "pause"})
check("pause works in the last seconds of the queue", wait(lambda: api(f"/api/zones/{zone}")["state"] == "paused" and events().count("stop") > stops, 2), (api(f"/api/zones/{zone}")["state"], round(time.time() - t0, 1)))
near_end()
api(f"/api/zones/{zone}/queue", {"album_id": album["id"], "mode": "append"})
time.sleep(8)
z = api(f"/api/zones/{zone}")
check("tracks added at the end keep playing", z["state"] == "playing" and z["index"] == 3, (z["state"], z["index"]))
api(f"/api/zones/{zone}/control", {"action": "stop"})
# queue edits while the next track is already decoded ahead (last seconds of a track)
tracks = api(f"/api/albums/{album['id']}")["tracks"]
zs = lambda: api(f"/api/zones/{zone}")
def near_end_of_first():
    api(f"/api/zones/{zone}/control", {"action": "repeat", "mode": "off"})
    api(f"/api/zones/{zone}/queue", {"album_id": album["id"], "mode": "replace"})
    time.sleep(1.5)
    api(f"/api/zones/{zone}/control", {"action": "seek", "position_ms": 84_000})
    time.sleep(2)  # Tone 2 is now decoded ahead

near_end_of_first()
opens = events().count("stream_open")
api(f"/api/zones/{zone}/queue", {"track_ids": [tracks[2]["id"]], "mode": "next"})
time.sleep(2)
z = zs()
check("play next: current track keeps playing to its end", z["now_playing"]["title"] == "Tone 1" and z["position_ms"] > 85_000, (z["now_playing"]["title"], z["position_ms"]))
check("play next: lands right after the current track", wait(lambda: zs()["index"] == 1 and zs()["now_playing"]["title"] == "Tone 3", 10), (zs()["index"], zs()["now_playing"]["title"]))
check("play next: fresh stream at the track boundary", wait(lambda: events().count("stream_open") > opens, 5))
check("play next: queue order", [q["title"] for q in zs()["queue"]] == ["Tone 1", "Tone 3", "Tone 2", "Tone 3"], [q["title"] for q in zs()["queue"]])

near_end_of_first()
api_del = urllib.request.Request(f"{B}/api/zones/{zone}/queue/1", method="DELETE")
urllib.request.urlopen(api_del, timeout=10).read()
time.sleep(2)
z = zs()
check("remove upcoming track: current track not cut off", z["now_playing"]["title"] == "Tone 1" and z["position_ms"] > 85_000, (z["now_playing"]["title"], z["position_ms"]))
check("remove upcoming track: the one after follows", wait(lambda: zs()["now_playing"]["title"] == "Tone 3", 10), zs()["now_playing"]["title"])

near_end_of_first()
api(f"/api/zones/{zone}/control", {"action": "repeat", "mode": "one"})
check("repeat one near the end: the same track again", wait(lambda: zs()["position_ms"] < 5000 and zs()["index"] == 0, 12), (zs()["index"], zs()["position_ms"]))
api(f"/api/zones/{zone}/control", {"action": "repeat", "mode": "off"})
api(f"/api/zones/{zone}/control", {"action": "stop"})

# the speaker stops on its own (ran dry and gave up): Hearth notices and starts it again
api(f"/api/zones/{zone}/queue", {"album_id": album["id"], "mode": "replace"})
check("watchdog: playing again", wait(lambda: zs()["state"] == "playing" and fake().get("transport") == "PLAYING", 10), (zs()["state"], fake().get("transport")))
time.sleep(10)  # past the watchdog's first grace period
plays, opens = events().count("play"), events().count("stream_open")
urllib.request.urlopen("http://127.0.0.1:18400/drop").read()
check("watchdog: a speaker that stopped by itself is started again", wait(lambda: events().count("play") > plays and fake().get("transport") == "PLAYING", 15), events()[-6:])
check("watchdog: it fetches the stream again", wait(lambda: events().count("stream_open") > opens, 8), events()[-6:])
time.sleep(10)
# another app takes the speaker over: Hearth lets go instead of fighting
plays = events().count("play")
urllib.request.urlopen("http://127.0.0.1:18400/takeover").read()
check("watchdog: taken over by another app, Hearth stops using it", wait(lambda: zs()["state"] != "playing" or out["id"] not in [o for o in zs().get("outputs", [])], 15), (zs()["state"], zs().get("outputs")))
check("watchdog: and doesn't restart it", events().count("play") == plays, events()[-6:])
print(json.dumps({"ok": ok, "fail": fail}))
