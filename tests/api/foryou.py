"""Multi-user phase 6: favourites, preferences and "For you" per person.

- Favourites from before accounts stay the household's (guests) and are copied to the first
  admin; each person has their own after that; "is:fav" searches mean your own.
- Preferences (zone, appearance profile) per person, in /api/me.
- "For you" from a fixture (plays written into the database, genres on two albums, one album
  marked as new after the library's first scan): recently played, played a lot but not lately,
  more like your favourites (with the artist it's like), new from artists you like; a guest
  gets the household's.
"""
import json, os, sqlite3, time, urllib.error, urllib.request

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
        res = urllib.request.urlopen(r, timeout=15)
        t = res.read()
        return res.status, (json.loads(t) if t else None), res.headers
    except urllib.error.HTTPError as e:
        t = e.read()
        try:
            return e.code, json.loads(t), e.headers
        except Exception:
            return e.code, None, e.headers


albums = {a["title"]: a for a in req("/api/albums")[1]}
artists = {a["name"]: a for a in req("/api/artists")[1]}
fl, comp, longt, sync = albums["First Light"], albums["Compressed"], albums["Long Tones"], albums["Sync"]
# favourites before there are accounts: the household's
req("/api/favorites", "POST", {"kind": "album", "id": comp["id"]})
_, _, h = req("/api/setup", "POST", {"name": "Admin", "password": "admin-pass-1"})
admin = h.get("set-cookie").split(";")[0]
for n, role in [("Uma", "user"), ("Leo", "listener")]:
    req("/api/users", "POST", {"name": n, "role": role, "password": f"{n.lower()}-pass-1"}, cookie=admin)
login = lambda n: req("/api/login", "POST", {"name": n, "password": f"{n.lower()}-pass-1"})[2].get("set-cookie").split(";")[0]
uma, leo = login("Uma"), login("Leo")
favs = lambda c=None: req("/api/favorites", cookie=c)[1]
check("the household's favourites: copied to the first admin, still there for guests", [a["id"] for a in favs(admin)["albums"]] == [comp["id"]] and [a["id"] for a in favs()["albums"]] == [comp["id"]])
check("…a new person starts with none", favs(uma)["albums"] == [] and favs(uma)["artists"] == [])
req("/api/favorites", "POST", {"kind": "artist", "id": artists["Test Band"]["id"]}, cookie=uma)
check("each person's own favourites", [a["name"] for a in favs(uma)["artists"]] == ["Test Band"] and favs(leo)["artists"] == [] and favs(admin)["artists"] == [] and favs()["artists"] == [])
req("/api/favorites", "POST", {"kind": "album", "id": fl["id"]}, cookie=leo)
req(f"/api/favorites/album/{comp['id']}", "DELETE", cookie=admin)
check("…removing one is only yours", favs(admin)["albums"] == [] and [a["id"] for a in favs()["albums"]] == [comp["id"]] and [a["id"] for a in favs(leo)["albums"]] == [fl["id"]])
q = lambda c: {t["album"] for t in req("/api/query?q=is:fav", cookie=c)[1]["tracks"]}
check("“is:fav” searches mean your own favourites", q(leo) == {"First Light"} and q(None) == {"Compressed"} and q(uma) == set(), (q(leo), q(None), q(uma)))

# ---- preferences
code, p, _ = req("/api/me/prefs", "PUT", {"zone": "zone-x", "profile": "night"}, cookie=uma)
check("preferences per person: zone and appearance profile", code == 200 and req("/api/me", cookie=uma)[1]["prefs"] == {"zone": "zone-x", "profile": "night"} and req("/api/me", cookie=leo)[1]["prefs"] == {}, p)
check("…changing one keeps the other", req("/api/me/prefs", "PUT", {"zone": "zone-y"}, cookie=uma)[1] == {"zone": "zone-y", "profile": "night"})
check("…guests have none", req("/api/me")[1]["prefs"] is None and req("/api/me/prefs", "PUT", {"zone": "z"})[0] == 403)

# ---- For you
uid = next(u["id"] for u in req("/api/users", cookie=admin)[1] if u["name"] == "Uma")
now = int(time.time() * 1000)
db = sqlite3.connect(DB, timeout=10)
track = lambda album: db.execute("SELECT id, title, artist FROM tracks WHERE album_id = ? LIMIT 1", (album,)).fetchone()
ins = lambda t, album, who: db.execute("INSERT INTO plays(kind, started, ended, played_ms, counted, track_id, title, artist, album, album_id, zone_name, outputs, user_id, user_name) "
                                       "VALUES ('library', ?, ?, 200000, 1, ?, ?, ?, 'x', ?, 'Living', '[]', ?, ?)", (t, t + 200000, track(album)[0], track(album)[1], track(album)[2], album, who, "Uma" if who else None))
for i in range(3):
    ins(now - 40 * 86_400_000 + i * 300_000, comp["id"], uid)     # played a lot, 40 days ago
ins(now - 2 * 3600_000, longt["id"], uid)                         # played lately
ins(now - 3600_000, longt["id"], uid)
ins(now - 1800_000, fl["id"], None)                               # a guest
db.execute("UPDATE tracks SET genre = 'Ambient' WHERE album_id IN (?, ?)", (fl["id"], sync["id"]))
born = int(time.time()) - 10 * 86400
db.execute("INSERT OR REPLACE INTO meta(key, value) VALUES ('library_born', ?)", (str(born),))
db.execute("UPDATE albums SET added_at = ?", (born - 86400,))
db.execute("UPDATE albums SET added_at = ? WHERE id = ?", (int(time.time()) - 86400, longt["id"]))
db.commit()
db.close()
fy = req("/api/foryou", cookie=uma)[1]
ids = lambda k: [a["id"] for a in fy[k]]
check("recently played: her albums, the last one first", ids("recent") == [longt["id"], comp["id"]], ids("recent"))
check("played a lot, not lately: Compressed (three plays, 40 days ago)", ids("lately") == [comp["id"]], ids("lately"))
check("more like her favourites: an album by an artist she doesn't know that shares their genre, “like Test Band”", ids("like") == [sync["id"]] and fy["like"][0]["like"] == "Test Band", fy["like"])
check("new from artists she likes: Long Tones (new, by an artist she plays)", ids("new") == [longt["id"]], ids("new"))
g = req("/api/foryou")[1]
check("a guest gets the household's (everyone's plays)", [a["id"] for a in g["recent"]][:1] == [fl["id"]], [a["id"] for a in g["recent"]])
check("Leo has played nothing: no recently played", req("/api/foryou", cookie=leo)[1]["recent"] == [])

print(json.dumps({"ok": ok, "fail": fail}))
