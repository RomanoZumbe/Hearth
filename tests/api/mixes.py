"""Automatic playlists, phases 2–5: plugins' rows on "For you" and the Mixes plugin
(plugins/mixes, a WASM backend), on the "mixes" test library (six artists in six genres).

- For you: Hearth lists the plugin's rows (`/api/foryou/plugins`), an item's tracks, and plays
  an item with the caller's own rights (`…/play`).
- Mixes from a seeded history, per person: On repeat, Forgotten favourites, Discover, Daily
  mixes; mood mixes from the genres (no sound features in tests); the household's own; a refresh.
- Smart playlists: saved searches with a sort and limits, `is:fav` meaning the owner's
  favourites, private or shared, only the owner changes them, a bad search is refused.
- Radio: a first batch like the seed without repeats, kept topped up on a silent virtual output,
  steering, only users keep one going, it stops when something else plays or when party mode
  turns its additions into requests.
"""
import json, os, sqlite3, sys, time, urllib.error, urllib.request

B = os.environ.get("HEARTH_URL", "http://127.0.0.1:9350")
DB = os.environ["HEARTH_DB"]
ok = fail = 0


def check(name, cond, info=""):
    global ok, fail
    if cond:
        ok += 1
        print("PASS", name)
    else:
        fail += 1
        print("FAIL", name, info)


def req(path, method="GET", body=None, cookie=None):
    h = {"content-type": "application/json"}
    if cookie:
        h["cookie"] = cookie
    r = urllib.request.Request(B + path, data=json.dumps(body).encode() if body is not None else None, method=method, headers=h)
    try:
        res = urllib.request.urlopen(r, timeout=30)
        t = res.read()
        return res.status, (json.loads(t) if t else None), res.headers
    except urllib.error.HTTPError as e:
        t = e.read()
        try:
            return e.code, json.loads(t), e.headers
        except Exception:
            return e.code, None, e.headers


def wait(cond, secs=20):
    end = time.time() + secs
    while time.time() < end:
        try:
            v = cond()
            if v:
                return v
        except Exception:
            pass
        time.sleep(0.3)
    return None


# ---- people, and the plugin switched on
_, _, h = req("/api/setup", "POST", {"name": "Admin", "password": "admin-pass-1"})
admin = h.get("set-cookie").split(";")[0]
for n, role in [("Uma", "user"), ("Leo", "listener")]:
    req("/api/users", "POST", {"name": n, "role": role, "password": f"{n.lower()}-pass-1"}, cookie=admin)
login = lambda n: req("/api/login", "POST", {"name": n, "password": f"{n.lower()}-pass-1"})[2].get("set-cookie").split(";")[0]
uma, leo = login("Uma"), login("Leo")
users = {u["name"]: u for u in req("/api/users", cookie=admin)[1]}
uid, aid = users["Uma"]["id"], users["Admin"]["id"]

p = next(x for x in req("/api/plugins", cookie=admin)[1]["plugins"] if x["id"] == "mixes")
check("the Mixes plugin is found, off until approved", p and not p.get("enabled"), p)
code, _, _ = req("/api/plugins/mixes", "PUT", {"approve": [x["id"] for x in p["permissions"]], "enabled": True}, cookie=admin)
check("…approved and switched on", code == 200, code)
check("…its backend runs, and it adds rows to For you", wait(lambda: req("/api/plugins/mixes/r/smart", cookie=admin)[0] == 200) and
      next(x for x in req("/api/plugins", cookie=admin)[1]["plugins"] if x["id"] == "mixes").get("foryou") is True)

# ---- the library and a seeded history
albums = {a["title"]: a for a in req("/api/albums", cookie=admin)[1]}
tracks = {}
for a in albums.values():
    for t in req(f"/api/albums/{a['id']}", cookie=admin)[1]["tracks"]:
        tracks[t["id"]] = {**t, "album_title": a["title"]}
by_album = lambda title: [t for t in tracks if tracks[t]["album_title"] == title]
artist_of = lambda t: tracks[t]["artist"]
check("the mixes library: 12 albums of 5 tracks", len(albums) == 12 and len(tracks) == 60, (len(albums), len(tracks)))

now = int(time.time() * 1000)
DAY = 86_400_000
db = sqlite3.connect(DB, timeout=10)


def play(t, when, who, name):
    x = tracks[t]
    db.execute("INSERT INTO plays(kind, started, ended, played_ms, counted, track_id, title, artist, album, album_id, zone_name, outputs, user_id, user_name) "
               "VALUES ('library', ?, ?, 2000, 1, ?, ?, ?, ?, ?, 'Living', '[]', ?, ?)", (when, when + 2000, t, x["title"], x["artist"], x["album_title"], x["album_id"], who, name))


jazz1, calm1, rock1, house1 = by_album("Blue Hour 1"), by_album("Calm Waters 1"), by_album("Loud Engines 1"), by_album("Night Floor 1")
for i, t in enumerate(jazz1):          # Uma: jazz a lot this week
    for k in range(3):
        play(t, now - (k + 1) * DAY - i * 60_000, uid, "Uma")
for i, t in enumerate(calm1):          # …ambient twice, in other sessions
    for k in range(2):
        play(t, now - (k + 2) * DAY - 6 * 3600_000 - i * 60_000, uid, "Uma")
for i, t in enumerate(rock1):          # …rock a lot, but four months ago
    for k in range(4):
        play(t, now - (120 + k) * DAY - i * 60_000, uid, "Uma")
for i, t in enumerate(house1):         # Admin: house this week, at other times
    for k in range(3):
        play(t, now - (k + 1) * DAY - 12 * 3600_000 - i * 60_000, aid, "Admin")
# sound features (as Hearth's analysis stores them; analysis itself is off in tests): the
# classical quartet's second album analysed as energetic, with tempos
q9 = by_album("Quartet Nine 2")
for i, t in enumerate(q9):
    path, mtime = db.execute("SELECT path, mtime FROM tracks WHERE id = ?", (t,)).fetchone()
    db.execute("INSERT OR REPLACE INTO track_analysis(path, mtime, version, status, analyzed_at, bpm, energy, danceability, moods) VALUES (?, ?, 3, 'ok', 0, ?, 0.9, 0.3, ',energetic,')",
               (path, mtime, 150 - i * 10))
db.commit()

# ---- For you: the plugin's rows
code, fy, _ = req("/api/foryou/plugins", cookie=uma)
rows = {r["id"]: r for r in (fy or {}).get("rows", []) if r["plugin"] == "mixes"}
check("For you lists the plugin's rows for the person asking", code == 200 and "mixes" in rows and "moods" in rows, (code, fy))
items = {i["id"]: i for i in rows.get("mixes", {}).get("items", [])}
check("…with its name and the items' covers and sizes", rows["mixes"]["plugin_name"] == "Mixes" and all(i["covers"] and i["count"] >= 5 for i in items.values()), rows.get("mixes"))
tr = lambda item, c=uma: req(f"/api/foryou/plugins/mixes/{item}/tracks", cookie=c)[1].get("tracks", [])

rep = tr("mix-onrepeat")
check("On repeat: what you played most in 30 days", rep and set(rep) <= set(jazz1 + calm1) and set(jazz1) <= set(rep), rep)
check("…no track twice", len(rep) == len(set(rep)))
check("…no artist three times running while others are left", not any(artist_of(rep[i]) == artist_of(rep[i + 1]) == artist_of(rep[i + 2]) for i in range(min(len(rep) - 2, 6))), [artist_of(t) for t in rep])
fg = tr("mix-forgotten")
check("Forgotten favourites: played a lot, not for months", set(fg) == set(rock1), fg)
disc = tr("mix-discover")
played = set(jazz1 + calm1 + rock1)
check("Discover: never played, close to your taste", disc and not set(disc) & played and {artist_of(t) for t in disc} <= {"Blue Hour", "Calm Waters", "Loud Engines"}, [(artist_of(t)) for t in disc])
check("Daily mixes from your three biggest styles", {"mix-daily1", "mix-daily2", "mix-daily3"} <= set(items) and items["mix-daily1"]["subtitle"] == "Rock", {k: v["subtitle"] for k, v in items.items()})
moods = {i["id"]: i for i in rows["moods"]["items"]}
check("mood mixes from the genres (no sound features here)", set(moods) == {"mix-mood-calm", "mix-mood-focus", "mix-mood-energetic", "mix-mood-party"}, list(moods))
calm = tr("mix-mood-calm")
check("…Calm: ambient and classical", calm and {artist_of(t) for t in calm} <= {"Calm Waters", "Quartet Nine"}, {artist_of(t) for t in calm})
en = tr("mix-mood-energetic")
check("…analysed tracks go by their sound: the quartet's analysed album is energetic, not calm", set(q9) <= set(en) and not set(q9) & set(calm), [artist_of(t) for t in en])
check("…the mood mixes say they come from the sound once there is some", moods["mix-mood-energetic"]["subtitle"] == "From the sound of your music", moods["mix-mood-energetic"])
party = tr("mix-mood-party")
check("…Party: house and hip hop", party and {artist_of(t) for t in party} <= {"Night Floor", "Block Words"}, {artist_of(t) for t in party})

rep_admin = tr("mix-onrepeat", admin)
check("each person their own: the admin's On repeat is the admin's house", set(rep_admin) == set(house1), rep_admin)
code, r, _ = req("/api/foryou/plugins", cookie=leo)
check("listeners get no plugin rows until an admin lets them use it", code == 200 and not [x for x in r["rows"] if x["plugin"] == "mixes"], r)
req("/api/plugins/mixes", "PUT", {"roles": {"listener": True}}, cookie=admin)
code, r, _ = req("/api/foryou/plugins", cookie=leo)
leo_rows = {x["id"] for x in r["rows"] if x["plugin"] == "mixes"}
check("…someone without plays gets the moods, no personal mixes", code == 200 and "moods" in leo_rows and "mixes" not in leo_rows, leo_rows)
check("…and can't ask for someone else's mix", req("/api/foryou/plugins/mixes/mix-forgotten/tracks", cookie=leo)[0] == 404)
code, r, _ = req("/api/plugins/mixes/r/refresh", "POST", cookie=uma)
check("a refresh makes your mixes again now", code == 200 and r["mixes"] >= 6, (code, r))
check("…the same picks from the same history on the same day", set(tr("mix-forgotten")) == set(fg))
check("a bad item is refused", req("/api/foryou/plugins/mixes/..%2Fx/tracks", cookie=uma)[0] in (400, 404) and req("/api/foryou/plugins/nope/x/tracks", cookie=uma)[0] == 404)

# ---- playing a mix (as the caller)
Z = req("/api/zones", cookie=admin)[1][0]["id"]
code, r, _ = req(f"/api/foryou/plugins/mixes/mix-onrepeat/play", "POST", {"zone": Z}, cookie=uma)
q = lambda: req(f"/api/zones/{Z}", cookie=admin)[1]
check("playing a mix queues its tracks in the zone", code == 200 and [x["track_id"] for x in q()["queue"]] == tr("mix-onrepeat"), (code, r))
req(f"/api/zones/{Z}/control", "POST", {"action": "stop"}, cookie=admin)  # (users may not replace what plays)
code, r, _ = req(f"/api/foryou/plugins/mixes/mix-onrepeat/play", "POST", {"zone": Z, "shuffle": True}, cookie=uma)
got = sorted(x["track_id"] for x in q()["queue"])
check("…shuffled, the same tracks", code == 200 and got == sorted(tr("mix-onrepeat")), (code, r, got, sorted(tr("mix-onrepeat"))))
req(f"/api/zones/{Z}/control", "POST", {"action": "stop"}, cookie=admin)

# ---- smart playlists
sm = lambda path="", method="GET", body=None, c=uma: req(f"/api/plugins/mixes/r/smart{path}", method, body, c)
code, s1, _ = sm("", "POST", {"name": "Jazz, by title", "query": "genre:jazz", "sort": "title", "limit_count": 7})
check("a smart playlist: a saved search", code == 201 and s1["mine"] and not s1["shared"], (code, s1))
t1 = sm(f"/{s1['id']}/tracks")[1]["tracks"]
titles = [tracks[t]["title"] for t in t1]
check("…its tracks: the search, sorted and limited", len(t1) == 7 and {artist_of(t) for t in t1} == {"Blue Hour"} and titles == sorted(titles, key=str.lower), titles)
code, s2, _ = sm("", "POST", {"name": "Short calm", "query": "genre:ambient", "sort": "random", "limit_minutes": 1, "shared": True})
t2 = sm(f"/{s2['id']}/tracks")[1]["tracks"]
check("…limited by minutes (2 s tracks: 30 in a minute, but the album has 10)", code == 201 and len(t2) == 10, (code, len(t2)))
req("/api/favorites", "POST", {"kind": "track", "id": rock1[0]}, cookie=uma)
code, s3, _ = sm("", "POST", {"name": "My favourites", "query": "is:fav"})
check("…is:fav means the owner's favourites", code == 201 and sm(f"/{s3['id']}/tracks")[1]["tracks"] == [rock1[0]], sm(f"/{s3['id']}/tracks")[1])
code, st, _ = sm("", "POST", {"name": "Quartet by tempo", "query": "album:\"Quartet Nine 2\"", "sort": "tempo"})
check("…sorted by tempo (sound features), slow to fast", code == 201 and sm(f"/{st['id']}/tracks")[1]["tracks"] == list(reversed(q9)), (code, st))
sm(f"/{st['id']}", "DELETE")
code, r, _ = sm("/preview", "POST", {"name": "x", "query": "artist:\"Night Floor\""})
check("a preview counts and shows a few", code == 200 and r["count"] == 10 and len(r["tracks"]) == 10, r)
code, r, _ = sm("", "POST", {"name": "", "query": "genre:jazz"})
check("…a name is needed", code == 400, (code, r))
code, r, _ = sm("", "POST", {"name": "x", "query": "genre:jazz", "sort": "loudest"})
check("…a sort it knows", code == 400 and "sort" in r["error"], (code, r))
fyr = {x["id"]: x for x in req("/api/foryou/plugins", cookie=uma)[1]["rows"] if x["plugin"] == "mixes"}
check("smart playlists are on For you", {f"smart-{s1['id']}", f"smart-{s2['id']}", f"smart-{s3['id']}"} <= {i["id"] for i in fyr["smart"]["items"]}, fyr.get("smart"))
leo_list = {s["id"] for s in sm(c=leo)[1]}
check("…others see only the shared ones", leo_list == {s2["id"]}, leo_list)
check("…a private one is not there for them", sm(f"/{s1['id']}/tracks", c=leo)[0] == 404 and req(f"/api/foryou/plugins/mixes/smart-{s1['id']}/tracks", cookie=leo)[0] == 404)
check("…only its owner changes a shared one", sm(f"/{s2['id']}", "PUT", {"name": "mine now", "query": "genre:rock"}, c=leo)[0] == 403 and sm(f"/{s2['id']}", "DELETE", c=leo)[0] == 403)
code, r, _ = sm(f"/{s1['id']}", "PUT", {"name": "Jazz, five", "query": "genre:jazz", "sort": "title", "limit_count": 5})
check("…the owner edits it", code == 200 and r["name"] == "Jazz, five" and len(sm(f"/{s1['id']}/tracks")[1]["tracks"]) == 5, (code, r))
code, _, _ = sm(f"/{s3['id']}", "DELETE")
check("…and deletes it", code == 200 and sm(f"/{s3['id']}")[0] == 404)
code, r, _ = req(f"/api/foryou/plugins/mixes/smart-{s1['id']}/play", "POST", {"zone": Z}, cookie=uma)
check("…and plays it from For you", code == 200 and len(q()["queue"]) == 5, (code, r))
req(f"/api/zones/{Z}/control", "POST", {"action": "stop"}, cookie=admin)

# ---- radio
seed = jazz1[0]
code, r, _ = req(f"/api/plugins/mixes/r/radio/seed?kind=track&id={seed}", cookie=uma)
first = r.get("tracks", []) if r else []
check("a radio starts with the seed, then tracks like it", code == 200 and first[0] == seed and len(first) == 11 and r["radio"] == {"kind": "track", "id": seed}, (code, r))
check("…no repeats", len(first) == len(set(first)))
close = sum(1 for t in first[1:6] if artist_of(t) == "Blue Hour")
check("…the closest first: mostly the same artist and style near the top", close >= 2, [artist_of(t) for t in first])
code, r, _ = req(f"/api/plugins/mixes/r/radio/seed?kind=album&id={albums['Night Floor 1']['id']}", cookie=uma)
check("…from an album too (its style first)", code == 200 and artist_of(r["tracks"][0]) in ("Night Floor", "Block Words"), [artist_of(t) for t in r["tracks"][:5]])
code, r, _ = req(f"/api/foryou/plugins/mixes/radio-track-{seed}/play", "POST", {"zone": Z}, cookie=uma)
check("starting a radio from For you queues the first batch", code == 200 and r["tracks"] == 11 and len(q()["queue"]) == 11, (code, r))
st = req(f"/api/plugins/mixes/r/radio/{Z}", cookie=uma)[1]
check("…and the radio follows the zone", st["active"] and st["seed"]["id"] == seed, st)
# near the end of the queue: it tops up (the outputs are silent virtual ones)
req(f"/api/zones/{Z}/control", "POST", {"action": "jump", "index": 8}, cookie=uma)
grown = wait(lambda: len(q()["queue"]) > 11 and q(), 20)
ids = [x["track_id"] for x in (grown or q())["queue"]]
check("near the end it adds more", grown is not None, len(ids))
check("…still no repeats", len(ids) == len(set(ids)), ids)
cur = q()
cur_track = cur["queue"][cur["index"]]["track_id"] if cur.get("index") is not None else ids[0]
code, _, _ = req("/api/plugins/mixes/r/radio/steer", "POST", {"zone": Z, "track": cur_track, "more": False}, cookie=uma)
st = req(f"/api/plugins/mixes/r/radio/{Z}", cookie=uma)[1]
check("steering: less like this", code == 200 and cur_track in st["disliked"], st)
code, _, _ = req("/api/plugins/mixes/r/radio/steer", "POST", {"zone": Z, "track": cur_track, "more": True}, cookie=uma)
st = req(f"/api/plugins/mixes/r/radio/{Z}", cookie=uma)[1]
check("…more like this (and not both)", code == 200 and cur_track in st["liked"] and cur_track not in st["disliked"], st)
check("…listeners don't steer or keep a radio going", req("/api/plugins/mixes/r/radio/steer", "POST", {"zone": Z, "track": cur_track, "more": True}, cookie=leo)[0] == 403
      and req("/api/plugins/mixes/r/radio/follow", "POST", {"zone": Z, "seed": {"kind": "track", "id": seed}, "tracks": []}, cookie=leo)[0] == 403)
# something else plays: the radio stops following
req(f"/api/zones/{Z}/queue", "POST", {"album_id": albums["Quartet Nine 1"]["id"], "mode": "replace"}, cookie=admin)
check("playing something else stops the radio", wait(lambda: not req(f"/api/plugins/mixes/r/radio/{Z}", cookie=uma)[1]["active"], 15))
req(f"/api/zones/{Z}/control", "POST", {"action": "stop"}, cookie=admin)

# party mode: what users add becomes a request, so a radio doesn't start (or keep going)
code, _, _ = req(f"/api/zones/{Z}/party", "PUT", {"on": True, "from": "everyone"}, cookie=admin)
code2, r, _ = req(f"/api/foryou/plugins/mixes/radio-track-{seed}/play", "POST", {"zone": Z}, cookie=uma)
st = req(f"/api/plugins/mixes/r/radio/{Z}", cookie=uma)[1]
check("party mode: a radio started by a user is a request, and doesn't follow the zone", code == 200 and code2 == 200 and r["zone"].get("requested") and not st["active"], (code, code2, r, st))
req(f"/api/zones/{Z}/party", "PUT", {"on": False}, cookie=admin)
req(f"/api/zones/{Z}/control", "POST", {"action": "stop"}, cookie=admin)

# switched off: its rows go from For you
req("/api/plugins/mixes", "PUT", {"enabled": False}, cookie=admin)
code, r, _ = req("/api/foryou/plugins", cookie=uma)
check("switching the plugin off takes its rows off For you", code == 200 and not [x for x in r["rows"] if x["plugin"] == "mixes"], (code, r))
check("…and its items with them", req("/api/foryou/plugins/mixes/mix-onrepeat/tracks", cookie=uma)[0] == 404)

print(json.dumps({"failures": fail, "passed": ok}, separators=(",", ":")))
sys.exit(1 if fail else 0)
