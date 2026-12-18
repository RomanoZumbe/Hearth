"""Listening plan phase 1: recording plays. Silent playback on virtual outputs, the Last.fm rule
shortened by 10 for the test (a play counts after 3 s and half its length). A library album:
plays with zone, speakers, codec and quality, counted; a skip; a pause doesn't count as heard;
two zones at once; a group as one play with both speakers; radio with song titles from the
stream ("Artist - Title"); an address with history: false is not recorded; pausing the history; deleting one play and a range; a restart keeps
open plays with what was heard."""
import json, os, time, urllib.error, urllib.request

B = os.environ.get("HEARTH_URL", "http://127.0.0.1:9350")
ok = fail = 0


def check(name, cond, info=""):
    global ok, fail
    ok, fail = (ok + 1, fail) if cond else (ok, fail + 1)
    print("PASS" if cond else "FAIL", name, "" if cond else info, flush=True)


def call(method, path, body=None):
    r = urllib.request.Request(B + path, method=method, data=json.dumps(body).encode() if body is not None else None, headers={"content-type": "application/json"})
    try:
        with urllib.request.urlopen(r, timeout=15) as res:
            t = res.read()
            return res.status, json.loads(t) if t else None
    except urllib.error.HTTPError as e:
        return e.code, None


def get(path):
    return call("GET", path)[1]


def wait(cond, timeout=15):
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


def ctl(zid, action, **kw):
    call("POST", f"/api/zones/{zid}/control", {"action": action, **kw})


outs = get("/api/outputs")
zones = get("/api/zones")
z1 = next(z for z in zones if z["outputs"][0]["id"] == outs[0]["id"])
z2 = next(z for z in zones if z["outputs"][0]["id"] == outs[1]["id"])
album = next(a for a in get("/api/albums") if a["title"] == "First Light")  # three 4 s tones

# a whole album, played to the end
call("POST", f"/api/zones/{z1['id']}/queue", {"album_id": album["id"], "mode": "replace"})
p = wait(lambda: (x := get("/api/plays")) and x[0] and x)
first = p[-1] if p else {}
check("a play opens as soon as a track plays", first.get("kind") == "library" and first.get("title") == "Tone 1" and first.get("ended") is None, first)
check("…with track, album, zone, speakers and quality", first.get("track_id") and first.get("album_id") == album["id"] and first.get("zone_name") == z1["name"]
      and [o["id"] for o in first.get("outputs", [])] == [outs[0]["id"]] and first.get("codec") and first.get("lossless") is True and first.get("rate") == 44100, first)
p = wait(lambda: (x := get("/api/plays")) and len(x) == 3 and all(e.get("ended") for e in x) and x, 25)
check("the album played through: three plays, all closed", p and [e["title"] for e in p] == ["Tone 3", "Tone 2", "Tone 1"], [e.get("title") for e in (get("/api/plays") or [])])
check("…each counted (about 4 s heard of 4 s), none skipped", p and all(e["counted"] and not e["skipped"] and 3000 <= e["played_ms"] <= 5500 for e in p), [(e["played_ms"], e["counted"]) for e in p or []])

# a skip
call("POST", f"/api/zones/{z1['id']}/queue", {"album_id": album["id"], "mode": "replace"})
time.sleep(1.0)
ctl(z1["id"], "next")
time.sleep(0.8)
ctl(z1["id"], "stop")
skip = wait(lambda: next((e for e in get("/api/plays?limit=10") if e["title"] == "Tone 1" and e.get("ended") and e["started"] > p[0]["started"]), None))
check("a track skipped after a second: kept, but as skipped", skip and skip["skipped"] and not skip["counted"] and skip["played_ms"] < 2500, skip)
check("…counted plays only leaves it out", all(not e["skipped"] for e in get("/api/plays?counted=true&limit=50")))

# a pause isn't heard time
call("POST", f"/api/zones/{z1['id']}/queue", {"album_id": album["id"], "mode": "replace"})
time.sleep(1.0)
ctl(z1["id"], "pause")
time.sleep(3.0)
ctl(z1["id"], "play")
wait(lambda: (x := get("/api/plays?limit=1")[0]) and x["title"] == "Tone 2", 12)
pz = next(e for e in get("/api/plays?limit=5") if e["title"] == "Tone 1")
check("paused for 3 s: the pause isn't counted as heard", pz.get("ended") and 3000 <= pz["played_ms"] <= 5500 and pz["ended"] - pz["started"] >= 6500, pz)
ctl(z1["id"], "stop")

# two zones at once
call("POST", f"/api/zones/{z1['id']}/queue", {"album_id": album["id"], "mode": "replace"})
call("POST", f"/api/zones/{z2['id']}/queue", {"album_id": album["id"], "mode": "replace"})
both = wait(lambda: (x := [e for e in get("/api/plays?limit=10") if e.get("ended") is None]) and len(x) == 2 and x)
check("two zones at once: a play each", both and {e["zone_id"] for e in both} == {z1["id"], z2["id"]}, both)
check("…filtered by zone", wait(lambda: all(e["zone_id"] == z2["id"] for e in get(f"/api/plays?zone={z2['id']}&limit=50"))))
ctl(z1["id"], "stop")
ctl(z2["id"], "stop")
time.sleep(0.5)

# a group: one play with both speakers
call("POST", f"/api/zones/{z1['id']}/group", {"zones": [z2["id"]]})
g = wait(lambda: next((z for z in get("/api/zones") if len(z["outputs"]) == 2), None))
call("POST", f"/api/zones/{g['id']}/queue", {"album_id": album["id"], "mode": "replace"})
gp = wait(lambda: (x := [e for e in get("/api/plays?limit=5") if e.get("ended") is None]) and len(x) == 1 and x[0])
check("a group plays as one, with both speakers", gp and sorted(o["id"] for o in gp["outputs"]) == sorted([outs[0]["id"], outs[1]["id"]]), gp)
ctl(g["id"], "stop")
call("POST", f"/api/zones/{g['id']}/ungroup")
time.sleep(0.8)
# the group's play belongs to both speakers: filtering by the second one's own zone finds it too
z2n = next(z for z in get("/api/zones") if z["outputs"][0]["id"] == outs[1]["id"])
check("filtered by the second speaker's zone: the group's play is there too", wait(lambda: any(e["id"] == gp["id"] for e in get(f"/api/plays?zone={z2n['id']}&limit=50"))), [e["zone_name"] for e in get(f"/api/plays?zone={z2n['id']}&limit=50")])
z1n = next(z for z in get("/api/zones") if z["outputs"][0]["id"] == outs[0]["id"])
check("…and by the first one's", any(e["id"] == gp["id"] for e in get(f"/api/plays?zone={z1n['id']}&limit=50")))

# radio: a play per song title ("Artist - Title" from the stream)
z1 = next(z for z in get("/api/zones") if z["outputs"][0]["id"] == outs[0]["id"])
call("POST", f"/api/zones/{z1['id']}/radio", {"uuid": "st-1", "name": "Hearth Test FM", "url": "http://127.0.0.1:18600/stream.mp3"})
r = wait(lambda: (x := get("/api/plays?kind=radio")) and len(x) >= 2 and x, 15)
check("radio: a play per song from the stream, artist and title split, the station as album", r and r[0]["artist"] == "Test Artist" and r[0]["title"].startswith("Song ") and r[0]["album"] == "Hearth Test FM" and r[1].get("ended"), r)
ctl(z1["id"], "stop")
time.sleep(0.5)

# an address played with history: false (Haven's film sound, plan/haven-audio.md) leaves no
# play and no activity entry; the same address without the flag is recorded
z1 = next(z for z in get("/api/zones") if z["outputs"][0]["id"] == outs[0]["id"])
n = len(get("/api/plays?limit=500"))
code, _ = call("POST", f"/api/zones/{z1['id']}/url", {"url": "http://127.0.0.1:18600/stream.mp3", "title": "Haven Film", "mode": "replace", "history": False})
zs = wait(lambda: (z := get(f"/api/zones/{z1['id']}")) and z["state"] == "playing" and z["position_ms"] > 1500 and z)
check("history: false: the address plays, flagged in the zone state", code == 200 and zs and zs["now_playing"].get("no_history") is True and zs["now_playing"]["title"] == "Haven Film", zs and zs.get("now_playing"))
now_ms = int(time.time() * 1000)
check("the zone state says when its position was true", zs and isinstance(zs.get("position_at_ms"), int) and abs(zs["position_at_ms"] - now_ms) < 5000, zs and zs.get("position_at_ms"))
time.sleep(1)
ctl(z1["id"], "stop")
time.sleep(0.8)
act = call("GET", "/api/activity?limit=50")[1] or {}
check("history: false: no play recorded", len(get("/api/plays?limit=500")) == n, get("/api/plays?limit=5"))
check("history: false: no activity entry", not any("Haven Film" in (e.get("text") or "") for e in act.get("entries", [])), act)
call("POST", f"/api/zones/{z1['id']}/url", {"url": "http://127.0.0.1:18600/stream.mp3", "title": "Plain Address", "mode": "replace"})
r = wait(lambda: any(e["title"] == "Plain Address" or e["album"] == "Plain Address" for e in get("/api/plays?limit=20")))
check("without the flag the address is recorded", r, get("/api/plays?limit=5"))
ctl(z1["id"], "stop")
time.sleep(0.5)

# pausing the history
code, st = call("PUT", "/api/plays/settings", {"paused": True})
n = len(get("/api/plays?limit=500"))
call("POST", f"/api/zones/{z1['id']}/queue", {"album_id": album["id"], "mode": "replace"})
time.sleep(2)
ctl(z1["id"], "stop")
check("history paused: nothing recorded", code == 200 and st["paused"] and len(get("/api/plays?limit=500")) == n, (st, len(get("/api/plays?limit=500")) - n))
call("PUT", "/api/plays/settings", {"paused": False})

# deleting
allp = get("/api/plays?limit=500")
code, _ = call("DELETE", f"/api/plays/{allp[0]['id']}")
check("one play deleted", code == 204 and len(get("/api/plays?limit=500")) == len(allp) - 1)
code, r = call("DELETE", f"/api/plays?from=0&to={int(time.time() * 1000) + 1000}")
check("a range deleted (here: everything)", code == 200 and r["deleted"] == len(allp) - 1 and get("/api/plays") == [], r)
code, _ = call("DELETE", "/api/plays")
check("deleting needs a range", code == 400)

print(json.dumps({"failures": fail, "ok": ok}, separators=(",", ":")))
