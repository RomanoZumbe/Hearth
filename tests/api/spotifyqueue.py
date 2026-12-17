"""Spotify library plan, phases 2–5: Spotify tracks in Hearth's queue, played through a Spotify
device. The fake Web API records what each device is told to play and keeps Spotify's queue;
the fake player page (tests/fakes/fake_browser.mjs) plays each track for its length (4 s),
takes the next from Spotify's queue without a gap, or stops at 0 like the SDK. Virtual
outputs only. Checks: an album, a single track and Liked Songs queued (with uri, cover,
length, who), played through the one device by a zone that has none of its own, gapless runs
through Spotify's queue, mixed with local tracks (the device pauses when local music plays),
pause and resume at the position, seeking, one stream for the account (another zone's start
pauses this one), the history, and Stop.
argv: sinks folder, fake browser log, fake Web API log."""
import json, os, sys, time, urllib.error, urllib.parse, urllib.request
import http.client

B = os.environ.get("HEARTH_URL", "http://127.0.0.1:9350")
SINKS, BLOG, APILOG = sys.argv[1], sys.argv[2], sys.argv[3]
ok = fail = 0


def check(name, cond, info=""):
    global ok, fail
    ok, fail = (ok + 1, fail) if cond else (ok, fail + 1)
    print("PASS" if cond else "FAIL", name, "" if cond else info, flush=True)


def call(method, path, body=None, base=None):
    r = urllib.request.Request((base or B) + path, method=method, data=json.dumps(body).encode() if body is not None else None, headers={"content-type": "application/json"})
    try:
        with urllib.request.urlopen(r, timeout=20) as res:
            t = res.read()
            return res.status, json.loads(t) if t else None
    except urllib.error.HTTPError as e:
        t = e.read()
        try:
            return e.code, json.loads(t) if t else None
        except ValueError:
            return e.code, None


def raw_get(url):
    u = urllib.parse.urlsplit(url)
    c = http.client.HTTPConnection(u.hostname, u.port, timeout=15)
    c.request("GET", u.path + (f"?{u.query}" if u.query else ""))
    r = c.getresponse()
    return r.status, r.getheader("location"), r.read()


def login():
    _, loc, _ = raw_get(f"{B}/api/spotify/login?origin={urllib.parse.quote(B)}")
    _, back, _ = raw_get(loc)
    raw_get(back)


def wait(cond, timeout=15):
    end = time.time() + timeout
    while time.time() < end:
        try:
            v = cond()
            if v:
                return v
        except Exception:
            pass
        time.sleep(0.1)
    return None


def blog():
    try:
        return [json.loads(l) for l in open(BLOG)]
    except FileNotFoundError:
        return []


def api_log():
    try:
        return json.load(open(APILOG))
    except (FileNotFoundError, ValueError):
        return []


def plays_put():
    """The Web API play requests with a track list, as (device, uris, position)."""
    out = []
    for c in api_log():
        if c.get("method") == "PUT" and c["path"].startswith("/spotify/v1/me/player/play") and (c.get("body") or {}).get("uris"):
            dev = urllib.parse.parse_qs(urllib.parse.urlsplit(c["path"]).query).get("device_id", [""])[0]
            out.append((dev, c["body"]["uris"], c["body"].get("position_ms", 0)))
    return out


def queued_posts():
    return [urllib.parse.parse_qs(urllib.parse.urlsplit(c["path"]).query).get("uri", [""])[0] for c in api_log() if c.get("method") == "POST" and "/me/player/queue" in c["path"]]


def zone_of(output):
    return next(z for z in call("GET", "/api/zones")[1] if any(o["id"] == output for o in z["outputs"]))


def snap(zid):
    return call("GET", f"/api/zones/{zid}")[1]


def ctl(zid, action, **kw):
    return call("POST", f"/api/zones/{zid}/control", {"action": action, **kw})


def device_quiet(n):
    """The device's last word since `n`: paused by Hearth, or its track ended (4 s tracks may end first)."""
    last = [e for e in blog()[n:] if e["event"] in ("play", "queued-next", "ended") or (e["event"] == "cmd" and e["action"] == "pause")]
    return bool(last) and (last[-1]["event"] == "ended" or last[-1].get("action") == "pause")


def cmds_since(n):
    return [(e["action"], e.get("value")) for e in blog()[n:] if e["event"] == "cmd"]


call("PUT", "/api/spotify", {"client_id": "testclient"})
login()
call("PUT", "/api/spotify/devices", [{"output": "null-1", "name": "Hearth – Kitchen"}])
d = wait(lambda: (lambda d: d if d and d["state"] == "ready" else None)(call("GET", "/api/spotify")[1]["devices"][0]))
check("a Spotify device for the first speaker, ready", d, call("GET", "/api/spotify")[1]["devices"])
DID = d["id"]
SID = f"fake-{DID}"
A = zone_of("null-1")["id"]  # the device's own zone
Z = zone_of("null-2")["id"]  # a zone without a Spotify device of its own

# ---- phase 2: an album into Hearth's queue
c, r = call("POST", f"/api/zones/{Z}/queue", {"spotify": {"kind": "album", "id": "shorts"}, "mode": "replace"})
check("a Spotify album goes into Hearth's queue", c == 200, (c, r))
s = wait(lambda: (x := snap(Z)) and x["state"] == "playing" and x)
q = (s or snap(Z))["queue"]
check("…its tracks as queue entries: title, artist, album, length, cover, uri", [(e["title"], e["uri"], e["source"], e["duration_ms"]) for e in q] == [("Short One", "spotify:track:s1", "spotify", 4000), ("Short Two", "spotify:track:s2", "spotify", 4000), ("Short Three", "spotify:track:s3", "spotify", 4000)]
      and q[0]["artist"] == "Short Player" and q[0]["album"] == "Short Pieces" and q[0]["art_url"] == "https://i.example/shorts", q)

# ---- phase 3: played through the device (the zone has none of its own)
check("…the zone has the one Spotify device play the first track", wait(lambda: (SID, ["spotify:track:s1"], 0) in plays_put()), plays_put())
check("…and plays it", s and s["now_playing"]["title"] == "Short One", s and s["now_playing"])

# ---- phase 4: gapless through Spotify's queue
check("the next Spotify entry goes into Spotify's queue ahead of the end", wait(lambda: "spotify:track:s2" in queued_posts()), queued_posts())
s2 = wait(lambda: (x := snap(Z)) and x["index"] == 1 and x)
check("…the zone moves on to it", s2 and s2["now_playing"]["title"] == "Short Two", snap(Z)["index"])
check("…without starting it again (gapless)", not any(u == ["spotify:track:s2"] for _, u, _ in plays_put()), plays_put())
s3 = wait(lambda: (x := snap(Z)) and x["index"] == 2 and x, 12)
check("…and the third", s3 and s3["now_playing"]["title"] == "Short Three")
end = wait(lambda: (x := snap(Z)) and x["state"] == "stopped" and x, 15)
check("the last one ends (Spotify stops after it): the queue is done", end, snap(Z)["state"])

# ---- regrouping while a Spotify track plays: the zone still goes on at its end
call("POST", f"/api/zones/{Z}/queue", {"spotify": {"kind": "album", "id": "shorts"}, "mode": "replace"})
wait(lambda: snap(Z)["state"] == "playing" and snap(Z)["position_ms"] > 800)
c, g = call("POST", f"/api/zones/{Z}/group", {"zones": [A]})
check("grouping another speaker in while a Spotify track plays", c == 200, (c, g))
check("…the zone still moves on to the next track", wait(lambda: snap(Z)["index"] >= 1, 15), (snap(Z)["index"], snap(Z)["state"]))
check("…and ungrouping again", call("POST", f"/api/zones/{Z}/ungroup", {})[0] < 300 and wait(lambda: zone_of("null-1")["id"] != zone_of("null-2")["id"]))
ctl(Z, "stop")
wait(lambda: snap(Z)["state"] == "stopped")

# ---- the device's report of the end gets lost: the zone goes on after the track's length
open(os.path.join(SINKS, "noend"), "w").close()
call("POST", f"/api/zones/{Z}/queue", {"spotify": {"kind": "track", "id": "s1"}, "mode": "replace"})
call("POST", f"/api/zones/{Z}/queue", {"album_id": next(a["id"] for a in call("GET", "/api/albums")[1] if a["title"] == "First Light"), "mode": "append"})
check("a Spotify track whose end isn't reported: the zone goes on by itself", wait(lambda: snap(Z)["now_playing"]["title"] == "Tone 1", 20), snap(Z)["now_playing"]["title"])
os.remove(os.path.join(SINKS, "noend"))
ctl(Z, "stop")
wait(lambda: snap(Z)["state"] == "stopped")
Z = zone_of("null-2")["id"]
A = zone_of("null-1")["id"]

# ---- the history
pl = wait(lambda: (x := [p for p in call("GET", "/api/plays?limit=20")[1] if p.get("source") == "spotify"]) and len(x) >= 3 and x, 10)
check("the history has each Spotify track", pl and {p["title"] for p in pl} >= {"Short One", "Short Two", "Short Three"}, [(p.get("title"), p.get("source")) for p in call("GET", "/api/plays?limit=20")[1]])

# ---- mixed with your own music
call("POST", f"/api/zones/{Z}/queue", {"album_id": next(a["id"] for a in call("GET", "/api/albums")[1] if a["title"] == "First Light"), "mode": "replace"})
wait(lambda: snap(Z)["state"] == "playing")
c, _ = call("POST", f"/api/zones/{Z}/queue", {"spotify": {"kind": "track", "id": "s2"}, "mode": "next"})
q = snap(Z)["queue"]
check("Play next with a Spotify track: it goes in after the local one", c == 200 and [e["title"] for e in q][:3] == ["Tone 1", "Short Two", "Tone 2"], [e["title"] for e in q])
n0 = len(plays_put())
check("…after the local track, the device plays it", wait(lambda: any(u == ["spotify:track:s2"] for _, u, _ in plays_put()[n0:]), 15), plays_put()[n0:])
b0 = len(blog())
check("…then your own music again", wait(lambda: snap(Z)["now_playing"]["title"] == "Tone 2", 15), snap(Z)["now_playing"]["title"])
check("…and the device is paused (nothing plays twice)", wait(lambda: ("pause", None) in cmds_since(b0), 6), cmds_since(b0))
ctl(Z, "stop")

# ---- pause and resume, seek
call("POST", f"/api/zones/{Z}/queue", {"spotify": {"kind": "album", "id": "shorts"}, "mode": "replace"})
wait(lambda: snap(Z)["state"] == "playing" and snap(Z)["position_ms"] > 1500)
b1 = len(blog())
ctl(Z, "pause")
check("pause: the zone pauses, the device too (or its track had just ended)", wait(lambda: snap(Z)["state"] == "paused" and device_quiet(b1), 6), (snap(Z)["state"], cmds_since(b1)))
paused_at = snap(Z)["position_ms"]
n1 = len(plays_put())
ctl(Z, "play")
check("…play: the track starts again where it was", wait(lambda: any(u == ["spotify:track:s1"] and pos >= 1000 and abs(pos - paused_at) < 1500 for _, u, pos in plays_put()[n1:]), 8), (paused_at, plays_put()[n1:]))
n2 = len(plays_put())
ctl(Z, "seek", position_ms=2500)
check("seeking: the track plays from there", wait(lambda: any(u == ["spotify:track:s1"] and pos == 2500 for _, u, pos in plays_put()[n2:]), 8), plays_put()[n2:])

# ---- one stream per account
wait(lambda: snap(Z)["state"] == "playing")
call("POST", f"/api/zones/{A}/queue", {"spotify": {"kind": "track", "id": "s3"}, "mode": "replace"})
check("another zone starts Spotify: it plays there", wait(lambda: snap(A)["state"] == "playing" and snap(A)["now_playing"]["title"] == "Short Three", 10), snap(A)["now_playing"])
check("…and this zone pauses (one account plays in one place)", wait(lambda: snap(Z)["state"] == "paused", 8), snap(Z)["state"])
ctl(A, "stop")

# ---- Spotify tracks like library ones: favourites, Hearth playlists, saving a queue
S1 = {"uri": "spotify:track:s1", "title": "Short One", "artist": "Short Player", "album": "Short Pieces", "cover": "https://i.example/shorts", "duration_ms": 4000, "album_id": "shorts"}
check("a Spotify track as a favourite", call("POST", "/api/favorites", {"kind": "spotify", "item": S1})[0] == 204)
fav = call("GET", "/api/favorites")[1]
check("…listed with its details", [(t["uri"], t["title"], t["album_id"]) for t in fav["spotify"]] == [("spotify:track:s1", "Short One", "shorts")], fav.get("spotify"))
check("…a made-up uri is refused", call("POST", "/api/favorites", {"kind": "spotify", "item": dict(S1, uri="file:///etc/passwd")})[0] == 400)
call("POST", "/api/favorites", {"kind": "spotify", "item": S1, "remove": True})
check("…and taken out again", call("GET", "/api/favorites")[1]["spotify"] == [])
local = next(t for t in call("GET", f"/api/albums/{next(a['id'] for a in call('GET', '/api/albums')[1] if a['title'] == 'First Light')}")[1]["tracks"])
c, pl = call("POST", "/api/playlists", {"name": "Mixed"})
pid = pl["id"]
c, r = call("POST", f"/api/playlists/{pid}/tracks", {"track_ids": [local["id"]], "spotify_items": [S1]})
check("a Hearth playlist takes library and Spotify tracks together", c == 200 and r["added"] == 2, (c, r))
c, r = call("POST", f"/api/playlists/{pid}/tracks", {"spotify": {"kind": "album", "id": "shorts"}})
check("…a whole Spotify album too", c == 200 and r["added"] == 3, (c, r))
got = call("GET", f"/api/playlists/{pid}")[1]
check("…in order, the Spotify ones with their details", [(t["title"], (t.get("spotify") or {}).get("uri")) for t in got["tracks"]] == [("Tone 1", None), ("Short One", "spotify:track:s1"), ("Short One", "spotify:track:s1"), ("Short Two", "spotify:track:s2"), ("Short Three", "spotify:track:s3")], [(t["title"], t.get("spotify")) for t in got["tracks"]])
check("…counted with their length", got["playlist"]["track_count"] == 5 and got["playlist"]["duration_ms"] >= 16000, got["playlist"])
call("DELETE", f"/api/playlists/{pid}/entries/{got['tracks'][2]['entry']}")
check("…a Spotify entry can be removed", len(call("GET", f"/api/playlists/{pid}")[1]["tracks"]) == 4)
call("POST", f"/api/zones/{Z}/queue", {"playlist_id": pid, "mode": "replace"})
zq = wait(lambda: (x := snap(Z)) and len(x["queue"]) == 4 and x) or snap(Z)
check("playing the playlist: the zone queues both kinds in the playlist's order", [(e["title"], e.get("uri")) for e in zq["queue"]] == [("Tone 1", None), ("Short One", "spotify:track:s1"), ("Short Two", "spotify:track:s2"), ("Short Three", "spotify:track:s3")], [(e["title"], e.get("uri")) for e in zq["queue"]])
ctl(Z, "stop")
c, saved = call("POST", "/api/playlists", {"name": "From the queue", "from_zone": Z})
back = call("GET", f"/api/playlists/{saved['id']}")[1]["tracks"]
check("saving the queue as a playlist keeps its Spotify tracks, in order", c == 200 and saved["added"] == 4 and [t["title"] for t in back] == ["Tone 1", "Short One", "Short Two", "Short Three"] and not saved["left_out"], (saved, [t["title"] for t in back]))
c, r = call("POST", f"/api/zones/{Z}/queue", {"spotify_items": [S1, dict(S1, uri="spotify:track:../x")], "mode": "replace"})
check("queuing Spotify tracks the client has: only real Spotify uris", c == 200 and wait(lambda: [e.get("uri") for e in snap(Z)["queue"]] == ["spotify:track:s1"]), (c, [e.get("uri") for e in snap(Z)["queue"]]))
ctl(Z, "stop")

# ---- Spotify forgot the idle device ("Device not found"): Hearth connects it again and plays
FAKE = "http://127.0.0.1:18600"
call("POST", "/spotify/control", {"forget": SID}, base=FAKE)
b3, n3 = len(blog()), len(plays_put())
c, r = call("POST", f"/api/zones/{Z}/queue", {"spotify": {"kind": "track", "id": "s1"}, "mode": "replace"})
check("Spotify forgot the device: Hearth has it connect again", wait(lambda: ("reconnect", None) in cmds_since(b3), 10), cmds_since(b3))
check("…and plays the track on it after all", wait(lambda: snap(Z)["state"] == "playing" and len([p for p in plays_put()[n3:] if p[1] == ["spotify:track:s1"]]) >= 2, 15), (snap(Z)["state"], plays_put()[n3:], snap(Z).get("error")))
check("…the device is ready again", call("GET", "/api/spotify")[1]["devices"][0]["state"] == "ready", call("GET", "/api/spotify")[1]["devices"])
ctl(Z, "stop")
wait(lambda: snap(Z)["state"] == "stopped")

# ---- phase 5: Liked Songs
sv = wait(lambda: (x := call("GET", "/api/spotify/saved")[1]) and len(x.get("tracks", [])) == 2 and x)
check("Liked Songs are read with the library (newest first)", sv and [t["title"] for t in sv["tracks"]] == ["Short Two", "Short Three"] and sv["state"]["tracks"] == 2, sv and sv.get("tracks"))
b2 = len(blog())
c, _ = call("POST", f"/api/zones/{Z}/queue", {"spotify": {"kind": "liked"}, "mode": "replace", "start": 1})
lq = wait(lambda: (x := snap(Z)) and [e["title"] for e in x["queue"]] == ["Short Two", "Short Three"] and x) or snap(Z)
check("Liked Songs into the queue, from the second", c == 200 and [e["title"] for e in lq["queue"]] == ["Short Two", "Short Three"] and lq["index"] == 1, (c, [e["title"] for e in lq["queue"]], lq["index"]))
ctl(Z, "stop")
check("Stop: the zone stops and the device is quiet (paused, or its track ended)", wait(lambda: snap(Z)["state"] == "stopped" and device_quiet(b2), 6), (snap(Z)["state"], [e for e in blog()[b2:] if e["event"] != "token"][-4:]))
check("refused without a connected account", call("DELETE", "/api/spotify/account")[0] < 300 and call("POST", f"/api/zones/{Z}/queue", {"spotify": {"kind": "album", "id": "shorts"}})[0] == 409)

print(json.dumps({"ok": ok, "fail": fail}))
