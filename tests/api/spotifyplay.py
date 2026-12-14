"""Spotify Connect plan, phases 4 and 5: what a Spotify device plays, its zone following it, and
playing from Hearth. The fake browser (tests/fakes/fake_browser.mjs) stands in for the SDK: it
plays three tracks, takes Hearth's commands and reads what "the Spotify app" does from a control
file; the fake Web API logs player requests. Zones play on virtual outputs only; volumes only
change on those.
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


def call(method, path, body=None):
    r = urllib.request.Request(B + path, method=method, data=json.dumps(body).encode() if body is not None else None, headers={"content-type": "application/json"})
    try:
        with urllib.request.urlopen(r, timeout=15) as res:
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


def cmds():
    return [(e["action"], e["value"]) for e in blog() if e["event"] == "cmd"]


def api_puts():
    try:
        return [c for c in json.load(open(APILOG)) if c.get("method") == "PUT"]
    except (FileNotFoundError, ValueError):
        return []


def app(do, value=None):
    with open(os.path.join(SINKS, f"app-{DID}.jsonl"), "a") as f:
        f.write(json.dumps({"do": do, "value": value}) + "\n")


def zone():
    return next(z for z in call("GET", "/api/zones")[1] if any(o["id"] == "null-1" for o in z["outputs"]))


def settle():
    # past the guards that keep both sides from fighting while a command is on its way
    time.sleep(4.5)


call("PUT", "/api/spotify", {"client_id": "testclient"})
login()
call("PUT", "/api/spotify/devices", [{"output": "null-1", "name": "Hearth – Kitchen"}])
d = wait(lambda: (lambda d: d if d and d["state"] == "ready" else None)(call("GET", "/api/spotify")[1]["devices"][0]))
check("a Spotify device for the first speaker, ready", d, call("GET", "/api/spotify")[1]["devices"])
DID = d["id"]
INPUT = f"spotify:{DID}"
check("options: Spotify controls the zone volume, by default", call("GET", "/api/spotify")[1]["options"]["volume_follows"] is True)
z0 = zone()
check("the zone isn't playing Spotify yet", z0.get("input") != INPUT and not z0.get("spotify"), z0.get("input"))

# ---- phase 4: Spotify starts in the app → the zone follows
app("play")
z = wait(lambda: (lambda z: z if z.get("input") == INPUT and z["state"] == "playing" and (z.get("recognized") or {}).get("title") == "New Born" else None)(zone()))
check("Spotify starts playing: its zone switches to the device's input and plays", z, (zone().get("input"), zone()["state"]))
r = (z or {}).get("recognized") or {}
check("…Now Playing shows the track like a library one (title, artist, album, cover, length)",
      r.get("artist") == "Muse" and r.get("album") == "Origin of Symmetry" and r.get("duration_ms") == 363000 and (r.get("source") == "spotify" or r.get("player") == "Spotify"), r)
sp = (z or {}).get("spotify") or {}
check("…and the upcoming tracks, shuffle and repeat (read-only queue)",
      [n["title"] for n in sp.get("next", [])] == ["Bliss", "Space Dementia"] and sp.get("playing") is True and sp.get("repeat") == "off" and sp.get("device") == DID, sp)
settle()

# Hearth's controls go to Spotify
zid = zone()["id"]
call("POST", f"/api/zones/{zid}/control", {"action": "next"})
check("Hearth's next: Spotify skips", wait(lambda: ("next", None) in cmds() and (zone().get("recognized") or {}).get("title") == "Bliss"), (cmds()[-3:], zone().get("recognized")))
call("POST", f"/api/zones/{zid}/control", {"action": "previous"})
check("…previous: back", wait(lambda: ("previous", None) in cmds() and (zone().get("recognized") or {}).get("title") == "New Born"), cmds()[-3:])
call("POST", f"/api/zones/{zid}/control", {"action": "seek", "position_ms": 60000})
check("…seek: Spotify seeks", wait(lambda: ("seek", 60000) in cmds()), cmds()[-3:])
call("POST", f"/api/zones/{zid}/control", {"action": "pause"})
check("…pause: Spotify and the zone pause", wait(lambda: ("pause", None) in cmds() and zone()["state"] == "paused" and (zone().get("spotify") or {}).get("playing") is False), (cmds()[-3:], zone()["state"]))
call("POST", f"/api/zones/{zid}/control", {"action": "play"})
check("…play: Spotify resumes and the zone plays", wait(lambda: ("resume", None) in cmds() and zone()["state"] == "playing" and zone().get("input") == INPUT), (cmds()[-3:], zone()["state"]))
settle()

# paused and played in the Spotify app
app("pause")
check("paused in the Spotify app: the zone pauses", wait(lambda: zone()["state"] == "paused"), zone()["state"])
settle()
app("play")
check("…played again: the zone plays", wait(lambda: zone()["state"] == "playing" and zone().get("input") == INPUT), zone()["state"])
settle()

# volume
app("volume", 0.42)
check("the Spotify app's slider moves the zone's volume", wait(lambda: all(o["volume"] == 42 for o in zone()["outputs"])), [o["volume"] for o in zone()["outputs"]])
call("POST", f"/api/zones/{zid}/control", {"action": "volume", "volume": 30})
check("…and Hearth's volume goes back to the slider", wait(lambda: ("volume", 0.3) in cmds()), cmds()[-3:])
c, _ = call("PUT", "/api/spotify/options", {"volume_follows": False})
check("the option can be switched off", c == 200 and call("GET", "/api/spotify")[1]["options"]["volume_follows"] is False)
app("volume", 0.8)
time.sleep(2)
check("…then the slider changes nothing in Hearth", all(o["volume"] == 30 for o in zone()["outputs"]), [o["volume"] for o in zone()["outputs"]])
call("PUT", "/api/spotify/options", {"volume_follows": True})

# shuffle and repeat go through the Web API
call("POST", f"/api/zones/{zid}/control", {"action": "shuffle", "enabled": True})
call("POST", f"/api/zones/{zid}/control", {"action": "repeat", "mode": "all"})
puts = [p["path"] for p in api_puts()]
check("shuffle and repeat: Spotify's Web API, for this device",
      any(p.startswith("/spotify/v1/me/player/shuffle?state=true") and f"device_id=fake-{DID}" in p for p in puts)
      and any(p.startswith("/spotify/v1/me/player/repeat?state=context") for p in puts), puts)
settle()

# Hearth plays something else → Spotify pauses
album = next(a for a in call("GET", "/api/albums")[1])
n_pause = cmds().count(("pause", None))
call("POST", f"/api/zones/{zid}/queue", {"album_id": album["id"], "mode": "replace"})
check("Hearth plays something else in that zone: Spotify is paused (never two sources)",
      wait(lambda: cmds().count(("pause", None)) > n_pause and zone().get("input") != INPUT), (cmds()[-3:], zone().get("input")))
call("POST", f"/api/zones/{zid}/control", {"action": "stop"})

# the listening history counts Spotify plays like other live inputs
plays = call("GET", "/api/history?limit=20")
check("the listening history has the Spotify tracks", plays[0] == 200 and "New Born" in json.dumps(plays[1]), plays[0])

# ---- phase 5: playing from Hearth
settle()
zid = zone()["id"]
puts0 = len(api_puts())
c, r = call("POST", f"/api/zones/{zid}/spotify/play", {"kind": "album", "id": "abc", "start": 1})
p = (api_puts()[puts0:] or [{}])[0]
check("Play on a zone: Spotify's Web API starts the album on the zone's device, at the chosen track",
      c == 202 and p.get("path", "").startswith(f"/spotify/v1/me/player/play?device_id=fake-{DID}") and p.get("body", {}).get("context_uri") == "spotify:album:abc" and p["body"]["offset"]["position"] == 1, (c, r, p))
check("…the zone switches to the device's input right away", wait(lambda: zone().get("input") == INPUT), zone().get("input"))
c, r = call("POST", f"/api/zones/{zid}/spotify/play", {"kind": "track", "id": "t2"})
check("…a single track", c == 202 and api_puts()[-1]["body"] == {"uris": ["spotify:track:t2"]}, api_puts()[-1:])
c, r = call("POST", f"/api/zones/{zid}/spotify/play", {"kind": "album", "id": "../x"})
check("…an id that isn't one: refused", c == 400, (c, r))
c, r = call("POST", f"/api/zones/{zid}/spotify/transfer")
check("Move here: what Spotify plays elsewhere moves to this zone's device", c == 202 and api_puts()[-1]["path"] == "/spotify/v1/me/player" and api_puts()[-1]["body"] == {"device_ids": [f"fake-{DID}"], "play": True}, (c, api_puts()[-1:]))
other = next(z for z in call("GET", "/api/zones")[1] if not any(o["id"] == "null-1" for o in z["outputs"]))
c, r = call("POST", f"/api/zones/{other['id']}/spotify/play", {"kind": "album", "id": "abc"})
check("a zone without a Spotify device: says how to add one", c == 409 and "Spotify device" in (r or {}).get("error", ""), (c, r))
c, lib = call("GET", "/api/spotify/library")
check("the account's library: playlists and saved albums",
      c == 200 and [p["name"] for p in lib["playlists"]] == ["Road Trip", "Chill", "Morning"] and lib["playlists"][0]["tracks"] == 2 and [a["title"] for a in lib["albums"]] == ["Origin of Symmetry", "OK Computer", "Live in Spotify"], (c, lib))
c, pl = call("GET", "/api/spotify/playlists/p1")
check("…a playlist with its tracks (missing ones left out)", c == 200 and pl["playlist"]["name"] == "Road Trip" and [t["title"] for t in pl["tracks"]] == ["New Born", "Bliss"], (c, pl))
c, r = call("POST", f"/api/zones/{zid}/spotify/play", {"kind": "playlist", "id": "p1"})
check("…played on the zone", c == 202 and api_puts()[-1]["body"]["context_uri"] == "spotify:playlist:p1", api_puts()[-1:])
call("POST", f"/api/zones/{zid}/control", {"action": "stop"})

# Spotify library plan, phase 0: what the account may do, tried read-only
c, st = call("GET", "/api/spotify")
check("a login from before the library permissions: they're listed as missing", c == 200 and "user-follow-read" in st["missing_scopes"] and "streaming" not in st["missing_scopes"], st.get("missing_scopes"))
puts = len(api_puts())
c, r = call("GET", "/api/spotify/check")
res = {x["name"]: x for x in (r or {}).get("checks", [])}
check("Check access tries every call the library needs", c == 200 and {"profile", "saved albums", "followed artists", "playlists", "Liked Songs", "player", "player queue", "album tracks", "playlist items", "search"} <= set(res), (c, r))
check("…reports what works", all(res[n]["ok"] for n in ("profile", "saved albums", "followed artists", "playlists", "player", "album tracks", "playlist items")), res)
check("…and what Spotify refuses, with its answer", not res["saved? (contains)"]["ok"] and res["saved? (contains)"]["result"].startswith("403") and res["Liked Songs"]["ok"], (res.get("saved? (contains)"), res.get("Liked Songs")))
check("…and the missing permissions", "user-library-modify" in r["missing_scopes"], r.get("missing_scopes"))
check("…saving and following only what is saved and followed already", all(x["path"].split("?")[0] in ("/spotify/v1/me/albums", "/spotify/v1/me/library", "/spotify/v1/me/following") and x["body"] is None for x in api_puts()[puts:]) and len(api_puts()) - puts == 4, api_puts()[puts:])
check("…the old save path refused, the library path allowed", not res["save album (already saved)"]["ok"] and res["save to library (already saved)"]["ok"] and res["follow via library (already followed)"]["ok"], res)
check("…the playlist's tracks through /items (the old path is refused)", res["playlist items"]["ok"] and not res["playlist tracks (older path)"]["ok"], res)

print(json.dumps({"ok": ok, "fail": fail}))
