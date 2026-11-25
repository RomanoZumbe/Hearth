"""Metadata plan phase 2: editing track and album metadata. Edits live in the database (the
files stay untouched), show at once, survive a rescan, can be reset per field (the file's value
is still readable), and regroup albums: renaming an album or its album artist moves it, and its
tags, favourite and own cover move along. Bad values are refused.
argv: the music folder of this suite's library (a private copy)."""
import hashlib, json, os, sys, time, urllib.error, urllib.request

B = os.environ.get("HEARTH_URL", "http://127.0.0.1:9350")
MUSIC = sys.argv[1]
ok = fail = 0


def check(name, cond, info=""):
    global ok, fail
    ok, fail = (ok + 1, fail) if cond else (ok, fail + 1)
    print("PASS" if cond else "FAIL", name, "" if cond else info, flush=True)


def call(method, path, body=None, data=None, headers=None):
    hd = dict(headers or {})
    if body is not None:
        data, hd["content-type"] = json.dumps(body).encode(), "application/json"
    r = urllib.request.Request(B + path, method=method, data=data, headers=hd)
    try:
        with urllib.request.urlopen(r, timeout=30) as res:
            return res.status, res.read()
    except urllib.error.HTTPError as e:
        return e.code, e.read()


def j(method, path, body=None):
    st, raw = call(method, path, body)
    try:
        return st, json.loads(raw) if raw else None
    except ValueError:
        return st, raw.decode(errors="replace")


def files_hash():
    h = hashlib.sha256()
    for root, _, names in sorted(os.walk(MUSIC)):
        for n in sorted(names):
            p = os.path.join(root, n)
            h.update(p.encode())
            with open(p, "rb") as f:
                h.update(f.read())
    return h.hexdigest()


def album_by_title(title):
    return next((a for a in j("GET", "/api/albums")[1] if a["title"] == title), None)


def rescan():
    call("POST", "/api/library/scan")
    time.sleep(0.5)
    for _ in range(100):
        if not j("GET", "/api/status")[1].get("scanning"):
            return
        time.sleep(0.2)


before_files = files_hash()
alb = album_by_title("First Light")
st, d = j("GET", f"/api/albums/{alb['id']}")
t1, t2, t3 = d["tracks"]
check("no edits to start with", d["edits"] == {}, d["edits"])

# one track
st, m = j("GET", f"/api/tracks/{t1['id']}/meta")
check("a track's metadata: shown, original, edited fields", st == 200 and m["current"]["title"] == "Tone 1" and m["original"]["title"] == "Tone 1" and m["edited"] == [] and m["current"]["year"] == 2021, m)
st, m = j("PATCH", f"/api/tracks/{t1['id']}/meta", {"set": {"title": "  Morning Tone ", "track_no": "5", "genre": "Drone"}})
check("title, number and genre edited (trimmed, number from text)", st == 200 and m["current"]["title"] == "Morning Tone" and m["current"]["track_no"] == 5 and m["current"]["genre"] == "Drone" and m["original"]["title"] == "Tone 1" and m["edited"] == ["title", "track_no", "genre"], m)
st, t = j("GET", f"/api/tracks/{t1['id']}")
check("…the library shows it at once", t["title"] == "Morning Tone" and t["track_no"] == 5 and t["genre"] == "Drone", t)
st, d = j("GET", f"/api/albums/{alb['id']}")
check("…the album page knows which fields are edited", sorted(d["edits"].get(str(t1["id"]), [])) == ["genre", "title", "track_no"], d["edits"])
st, res = j("GET", "/api/search?q=Morning")
check("…search finds the new title", any(x["id"] == t1["id"] for x in (res or {}).get("tracks", [])), res)
st, tags = j("GET", f"/api/tags/of/track/{t1['id']}")
check("…the edited genre becomes its genre tag", any(x["name"] == "Drone" for x in tags["tags"]), tags)

for name, body in [("an empty title", {"title": " "}), ("track number 0", {"track_no": 0}), ("a two-digit year", {"year": 77}),
                   ("an unknown field", {"path": "/etc/passwd"}), ("a title over 500 characters", {"title": "x" * 501})]:
    st, r = j("PATCH", f"/api/tracks/{t1['id']}/meta", {"set": body})
    check(f"refused: {name}", st == 400, (st, r))

# rescan keeps edits
rescan()
st, t = j("GET", f"/api/tracks/{t1['id']}")
check("a rescan keeps the edits", t["title"] == "Morning Tone" and t["track_no"] == 5, t)

# reset one field
st, m = j("PATCH", f"/api/tracks/{t1['id']}/meta", {"reset": ["title"]})
check("one field reset: back to the file's value, the others stay", m["current"]["title"] == "Tone 1" and m["current"]["track_no"] == 5 and "title" not in m["edited"], m)
st, m = j("PATCH", f"/api/tracks/{t1['id']}/meta", {"reset": ["track_no", "genre"]})
check("all reset: no edits left", m["edited"] == [] and m["current"]["track_no"] == 1 and m["current"]["genre"] == "Ambient", m)
st, d = j("GET", f"/api/albums/{alb['id']}")
check("…the album has no edits", d["edits"] == {}, d["edits"])

# several tracks at once
st, r = j("PATCH", "/api/tracks/meta", {"changes": [{"id": t2["id"], "set": {"title": "Second"}}, {"id": t3["id"], "set": {"title": "Third", "artist": "Guest Star"}}]})
check("several tracks in one go", st == 200 and r["tracks"] == {str(t2["id"]): alb["id"], str(t3["id"]): alb["id"]}, (st, r))
st, d = j("GET", f"/api/albums/{alb['id']}")
check("…each got its own values; the album stays together (album artist from the file)", [x["title"] for x in d["tracks"]] == ["Tone 1", "Second", "Third"] and d["tracks"][2]["artist"] == "Guest Star" and d["album"]["artist"] == "Test Band", d)
st, r = j("PATCH", "/api/tracks/meta", {"changes": [{"id": t2["id"], "set": {"title": "Fine"}}, {"id": t3["id"], "set": {"year": 12}}]})
check("one bad value: nothing is changed", st == 400 and j("GET", f"/api/tracks/{t2['id']}")[1]["title"] == "Second", (st, r))

# the album: tag, favourite and cover first, then rename it
st, tag = j("POST", "/api/tags", {"name": "Morning music"})
call("POST", f"/api/tags/of/album/{alb['id']}", {"id": tag["id"]})
call("POST", "/api/favorites", {"kind": "album", "id": alb["id"]})
st, favs = j("GET", "/api/favorites")
fav_before = any(a["id"] == alb["id"] for a in (favs or {}).get("albums", []))
png = bytes.fromhex("89504e470d0a1a0a0000000d4948445200000001000000010802000000907753de0000000c4944415408d763f8cfc0000003010100c9fe92ef0000000049454e44ae426082")
call("PUT", f"/api/albums/{alb['id']}/cover", data=png)

st, r = j("PATCH", f"/api/albums/{alb['id']}/meta", {"set": {"album": "First Light (Remastered)", "year": 2024}})
new_id = (r or {}).get("album_id")
check("the album renamed, with a new year", st == 200 and new_id, (st, r))
check("…clients learn where it went", [alb["id"], new_id] in r["moved"] or (alb["id"], new_id) in [tuple(x) for x in r["moved"]], r)
st, d2 = j("GET", f"/api/albums/{new_id}")
check("…all its tracks under the new title and year", d2["album"]["title"] == "First Light (Remastered)" and d2["album"]["year"] == 2024 and len(d2["tracks"]) == 3, d2.get("album"))
check("…the old album is gone", album_by_title("First Light") is None)
st, tags = j("GET", f"/api/tags/of/album/{new_id}")
check("…its tag moved along", any(x["id"] == tag["id"] for x in tags["tags"]), tags)
st, favs = j("GET", "/api/favorites")
check("…its favourite too", fav_before and any(a["id"] == new_id for a in favs.get("albums", [])), favs)
check("…and its own cover", d2["cover"]["custom"] is True and call("GET", f"/api/albums/{new_id}/art")[1] == png, d2["cover"])
check("…the per-track edits are kept", [x["title"] for x in d2["tracks"]] == ["Tone 1", "Second", "Third"])

st, r = j("PATCH", f"/api/albums/{new_id}/meta", {"set": {"album_artist": "The Test Band"}})
aid3 = r["album_id"]
st, d3 = j("GET", f"/api/albums/{aid3}")
check("album artist changed: the album moves to that artist", d3["album"]["artist"] == "The Test Band" and len(d3["tracks"]) == 3, d3.get("album"))
st, arts = j("GET", "/api/artists")
check("…the artist exists in the library", any(a["name"] == "The Test Band" for a in arts), [a["name"] for a in arts])
st, r = j("PATCH", f"/api/albums/{aid3}/meta", {"set": {"title": "x"}})
check("an album edit only takes album fields", st == 400, (st, r))

# reset the album fields: back to the original album, things move back
st, r = j("PATCH", f"/api/albums/{aid3}/meta", {"reset": ["album", "album_artist", "year"]})
back = album_by_title("First Light")
check("album fields reset: the original album is back", back and r["album_id"] == back["id"] and back["year"] == 2021, (r, back))
st, tags = j("GET", f"/api/tags/of/album/{back['id']}")
check("…its tag came back with it", any(x["id"] == tag["id"] for x in tags["tags"]), tags)

# track artists don't move the album; the album artist does (MP3 album, no album artist tag)
comp = album_by_title("Compressed")
st, dc = j("GET", f"/api/albums/{comp['id']}")
st, r = j("PATCH", "/api/tracks/meta", {"changes": [{"id": x["id"], "set": {"artist": "MP3 Band"}} for x in dc["tracks"]]})
comp2 = album_by_title("Compressed")
check("all tracks' artist changed: the album stays with its album artist", comp2 and comp2["id"] == comp["id"] and comp2["artist"] == "MP3 Person", comp2)
st, r = j("PATCH", f"/api/albums/{comp['id']}/meta", {"set": {"album_artist": "MP3 Band"}})
comp2 = album_by_title("Compressed")
check("…setting the album artist moves it", comp2 and comp2["artist"] == "MP3 Band", comp2)

rescan()
check("after another rescan everything is still as edited", album_by_title("Compressed")["artist"] == "MP3 Band" and j("GET", f"/api/tracks/{t2['id']}")[1]["title"] == "Second")
check("the music files were never touched", files_hash() == before_files)

print(json.dumps({"failures": fail, "ok": ok}, separators=(",", ":")))
