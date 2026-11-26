"""Library features: multiple artists, ReplayGain (tags + audible effect), playlists, favourites,
folder watching. argv: music dir (watched by the server), fake MPD log."""
import json, math, os, subprocess, sys, time, urllib.error, urllib.request

B = os.environ.get("HEARTH_URL", "http://127.0.0.1:9350")
MUSIC, LOG = sys.argv[1], sys.argv[2]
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
    t = urllib.request.urlopen(r, timeout=10).read()
    return json.loads(t) if t else None


def wait(fn, t=10):
    end = time.time() + t
    while time.time() < end:
        try:
            v = fn()
            if v:
                return v
        except Exception:
            pass
        time.sleep(0.3)


artists = {a["name"]: a for a in api("/api/artists")}
check("split artists listed", {"Alpha", "Beta", "Gamma"} <= set(artists), sorted(artists))
check("ampersand kept together", "Simon & Garfunkel" in artists, sorted(artists))
apps = api(f"/api/artists/{artists['Beta']['id']}/appearances")
check("Beta appears on Alpha's album", [a["title"] for a in apps] == ["Duets"], apps)
check("album artist has no appearances on own album", api(f"/api/artists/{artists['Alpha']['id']}/appearances") == [])
duets = next(a for a in api("/api/albums") if a["title"] == "Duets")
tracks = api(f"/api/albums/{duets['id']}")["tracks"]
check("ReplayGain read from tags", tracks[0].get("replaygain") == [-6.0, 0.5, -8.0, 0.5], tracks[0].get("replaygain"))

# ReplayGain is audible: the tone (1/8 FS upmixed to stereo: -21 dBFS) drops by the track gain (-6 dB)
api("/api/settings/playback", {"replaygain": {"mode": "track", "preamp_db": 0}}, "PUT")
check("playback setting saved", api("/api/settings/playback")["replaygain"]["mode"] == "track")
mpd_zone = next(o["zone_id"] for o in api("/api/outputs") if o["kind"] == "mpd")


def level():
    s = json.load(open(LOG))["streams"][-1]
    return 20 * math.log10(s["recent"] / 2 ** 23) if s.get("recent") else None


api(f"/api/zones/{mpd_zone}/queue", {"track_ids": [tracks[0]["id"]], "mode": "replace"})
time.sleep(3)
lv = level()
check("track gain −6 dB applied", lv is not None and abs(lv - (-27.1)) < 0.6, lv)  # tone: 1/8 FS, −3 dB mono→stereo
api(f"/api/zones/{mpd_zone}/control", {"action": "stop"})
api("/api/settings/playback", {"replaygain": {"mode": "off", "preamp_db": 0}}, "PUT")
api(f"/api/zones/{mpd_zone}/queue", {"track_ids": [tracks[0]["id"]], "mode": "replace"})
time.sleep(3)
lv = level()
check("off: original level", lv is not None and abs(lv - (-21.1)) < 0.6, lv)
api(f"/api/zones/{mpd_zone}/control", {"action": "stop"})

# playlists
pl = api("/api/playlists", {"name": "Road trip", "track_ids": [tracks[1]["id"]]})["id"]
api(f"/api/playlists/{pl}/tracks", {"album_id": duets["id"]})
p = api(f"/api/playlists/{pl}")
check("playlist with track + album", [t["title"] for t in p["tracks"]] == ["Duet 2", "Duet 1", "Duet 2"], [t["title"] for t in p["tracks"]])
api(f"/api/playlists/{pl}/move", {"from": 0, "to": 2})
api(f"/api/playlists/{pl}/tracks/0", method="DELETE")
p = api(f"/api/playlists/{pl}")
check("move and remove", [t["title"] for t in p["tracks"]] == ["Duet 2", "Duet 2"], [t["title"] for t in p["tracks"]])
api(f"/api/playlists/{pl}", {"name": "Road trip 2"}, "PATCH")
check("rename + summary", any(x["name"] == "Road trip 2" and x["track_count"] == 2 for x in api("/api/playlists")), api("/api/playlists"))
nz = next(o["zone_id"] for o in api("/api/outputs") if o["kind"] == "null")
api(f"/api/zones/{nz}/queue", {"playlist_id": pl, "mode": "replace"})
check("play playlist", len(api(f"/api/zones/{nz}")["queue"]) == 2)
saved = api("/api/playlists", {"name": "From queue", "from_zone": nz})["id"]
check("save queue as playlist", len(api(f"/api/playlists/{saved}")["tracks"]) == 2)
r = api(f"/api/playlists/{saved}/tracks", {"from_zone": nz})
check("add the queue to an existing playlist", r == {"added": 2, "left_out": {}} and len(api(f"/api/playlists/{saved}")["tracks"]) == 4, r)


def status(path, body):
    try:
        api(path, body)
        return 200
    except urllib.error.HTTPError as e:
        return e.code


# a radio station (unreachable, on the null output: silent) with the playlist after it
api(f"/api/zones/{nz}/radio", {"uuid": "t-radio", "name": "Test FM", "url": "http://127.0.0.1:9/stream"})
wait(lambda: api(f"/api/zones/{nz}")["queue"][0].get("source") == "radio")
check("a queue of only radio can't be saved", status("/api/playlists", {"name": "Only radio", "from_zone": nz}) == 400
      and status(f"/api/playlists/{saved}/tracks", {"from_zone": nz}) == 400 and all(x["name"] != "Only radio" for x in api("/api/playlists")))
api(f"/api/zones/{nz}/queue", {"playlist_id": pl, "mode": "append"})
wait(lambda: len(api(f"/api/zones/{nz}")["queue"]) == 3)
r = api("/api/playlists", {"name": "Mixed", "from_zone": nz})
check("radio left out, the tracks saved, and it says what was left out", r["added"] == 2 and r["left_out"] == {"radio": 1}
      and [t["title"] for t in api(f"/api/playlists/{r['id']}")["tracks"]] == ["Duet 2", "Duet 2"], r)
check("an unknown zone", status("/api/playlists", {"name": "X", "from_zone": "nope"}) == 404)
api(f"/api/playlists/{r['id']}", method="DELETE")
api(f"/api/zones/{nz}/control", {"action": "stop"})
api(f"/api/playlists/{saved}", method="DELETE")
check("delete playlist", all(x["id"] != saved for x in api("/api/playlists")))

# favourites
for kind, i in [("track", tracks[0]["id"]), ("album", duets["id"]), ("artist", artists["Gamma"]["id"])]:
    api("/api/favorites", {"kind": kind, "id": i})
f = api("/api/favorites")
check("favourites", [t["title"] for t in f["tracks"]] == ["Duet 1"] and [a["title"] for a in f["albums"]] == ["Duets"] and [a["name"] for a in f["artists"]] == ["Gamma"], f)
api(f"/api/favorites/track/{tracks[0]['id']}", method="DELETE")
check("unfavourite", api("/api/favorites")["tracks"] == [])

# folder watching: a new album shows up without a manual rescan
new = os.path.join(MUSIC, "added")
os.makedirs(new, exist_ok=True)
subprocess.run(["ffmpeg", "-loglevel", "error", "-y", "-f", "lavfi", "-i", "sine=frequency=660:duration=2", "-metadata", "title=Fresh",
                "-metadata", "artist=Newcomer", "-metadata", "album=Just Added", os.path.join(new, "01.flac")], check=True)
check("new album picked up by the watcher", wait(lambda: any(a["title"] == "Just Added" for a in api("/api/albums")), 20))
check("playlist survives the rescan", len(api(f"/api/playlists/{pl}")["tracks"]) == 2)
print(json.dumps({"ok": ok, "fail": fail}))
