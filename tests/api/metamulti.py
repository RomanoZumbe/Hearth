"""Metadata plan phase 3 (server side): editing several tracks at once. The multi-edit window's
track listing (values, file names, edited fields) and "Fill from MusicBrainz" (release search,
one release's tracks) against a fake MusicBrainz; only the search words go out.
argv: fake-source log file."""
import json, os, sys, urllib.error, urllib.request

B = os.environ.get("HEARTH_URL", "http://127.0.0.1:9350")
LOG = sys.argv[1]
ok = fail = 0


def check(name, cond, info=""):
    global ok, fail
    ok, fail = (ok + 1, fail) if cond else (ok, fail + 1)
    print("PASS" if cond else "FAIL", name, "" if cond else info, flush=True)


def j(method, path, body=None):
    data = json.dumps(body).encode() if body is not None else None
    r = urllib.request.Request(B + path, method=method, data=data, headers={"content-type": "application/json"} if data else {})
    try:
        with urllib.request.urlopen(r, timeout=30) as res:
            raw = res.read()
            return res.status, json.loads(raw) if raw else None
    except urllib.error.HTTPError as e:
        raw = e.read()
        try:
            return e.code, json.loads(raw)
        except ValueError:
            return e.code, raw.decode(errors="replace")


alb = next(a for a in j("GET", "/api/albums")[1] if a["title"] == "First Light")
tracks = j("GET", f"/api/albums/{alb['id']}")[1]["tracks"]
ids = [t["id"] for t in tracks]
j("PATCH", f"/api/tracks/{ids[1]}/meta", {"set": {"genre": "Drone"}})

st, rows = j("POST", "/api/tracks/meta/list", {"ids": [ids[2], ids[0], ids[1], 999999]})
check("several tracks listed in the order asked, unknown ids skipped", st == 200 and [r["id"] for r in rows] == [ids[2], ids[0], ids[1]], rows)
r0 = rows[1]
check("…with values, file name and length", r0["file"] == "01.flac" and r0["values"]["title"] == "Tone 1" and r0["values"]["album"] == "First Light" and r0["values"]["album_artist"] == "Test Band"
      and r0["values"]["track_no"] == 1 and r0["values"]["year"] == 2021 and r0["duration_ms"] > 3000, r0)
check("…and which fields are edited", rows[2]["edited"] == ["genre"] and rows[0]["edited"] == [], rows)
check("…never the path", all("path" not in r and "/" not in r["file"] for r in rows))

open(LOG, "w").close()
st, rels = j("GET", "/api/musicbrainz/releases?artist=Test%20Band&album=First%20Light")
check("MusicBrainz releases found, with date, country, format and track count", st == 200 and [r["id"] for r in rels] == ["rel-1", "rel-2"]
      and rels[0] == {"id": "rel-1", "title": "First Light (Deluxe)", "artist": "Test Band", "date": "2021-03-01", "country": "DE", "format": "CD", "tracks": 3}, rels)
q = [x for x in map(json.loads, open(LOG)) if x["path"] == "/mb/release/"]
check("…the search sent only the album and artist words", q and q[0]["query"]["query"] == 'release:"First Light" AND artist:"Test Band"' and q[0]["ua"].startswith("Hearth/"), q)
st, rel = j("GET", "/api/musicbrainz/releases/rel-1")
check("a release's tracks: disc, number, title, artist (own or the album's), length", st == 200 and rel["title"] == "First Light (Deluxe)" and rel["year"] == 2021 and rel["discs"] == 1
      and [(t["disc"], t["number"], t["title"], t["artist"]) for t in rel["tracks"]] == [(1, 1, "Sunrise", "Test Band"), (1, 2, "Midday", "Test Band feat. Guest"), (1, 3, "Sunset", "Test Band")]
      and rel["tracks"][0]["length_ms"] == 4000, rel)
st, r = j("GET", "/api/musicbrainz/releases/..%2Fetc")
check("a strange release id is refused before anything is sent", st in (400, 404, 502) and not any("etc" in x["path"] for x in map(json.loads, open(LOG))), (st, r))
st, r = j("GET", "/api/musicbrainz/releases?artist=x")
check("a search without an album is refused", st == 400, (st, r))

# the window's Save: per-track values in one go (from a tool), then one undo for all
st, r = j("PATCH", "/api/tracks/meta", {"changes": [{"id": i, "set": {"title": t, "track_no": n}} for i, t, n in zip(ids, ["Sunrise", "Midday", "Sunset"], [1, 2, 3])]})
st, rows = j("POST", "/api/tracks/meta/list", {"ids": ids})
check("saved per track", [x["values"]["title"] for x in rows] == ["Sunrise", "Midday", "Sunset"], rows)
st, r = j("PATCH", "/api/tracks/meta", {"changes": [{"id": x["id"], "reset": x["edited"]} for x in rows if x["edited"]]})
st, rows = j("POST", "/api/tracks/meta/list", {"ids": ids})
check("…and undone together", [x["values"]["title"] for x in rows] == ["Tone 1", "Tone 2", "Tone 3"] and all(not x["edited"] for x in rows), rows)

print(json.dumps({"failures": fail, "ok": ok}, separators=(",", ":")))
