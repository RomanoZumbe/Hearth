"""Tags: genres become tags (files and MusicBrainz), categories, user tags on albums/tracks/
playlists, central rename/merge/move/delete that survives rescans, per-item removal of genre
tags, playing a tag. argv: music dir, fake MusicBrainz request log."""
import json, os, subprocess, sys, time, urllib.error, urllib.request

B = os.environ.get("HEARTH_URL", "http://127.0.0.1:9350")
MUSIC, MBLOG = sys.argv[1], sys.argv[2]
ok = fail = 0


def check(name, cond, info=""):
    global ok, fail
    ok, fail = (ok + 1, fail) if cond else (ok, fail + 1)
    print("PASS" if cond else "FAIL", name, "" if cond else info, flush=True)


def api(path, body=None, method=None):
    r = urllib.request.Request(B + path, data=json.dumps(body).encode() if body is not None else None,
                               method=method or ("POST" if body is not None else "GET"), headers={"content-type": "application/json"})
    try:
        res = urllib.request.urlopen(r, timeout=10)
        t = res.read()
        return res.status, (json.loads(t) if t else None)
    except urllib.error.HTTPError as e:
        return e.code, json.loads(e.read() or b"null")


get = lambda p: api(p)[1]
tags = lambda: {t["name"]: t for t in get("/api/tags")}
cats = lambda: {c["name"]: c for c in get("/api/tags/categories")}
names = lambda lst: sorted(t["name"] for t in lst)


def rewrite(rel, genre, title):
    """Re-tag a file (new mtime) and rescan."""
    subprocess.run(["ffmpeg", "-loglevel", "error", "-y", "-f", "lavfi", "-i", "sine=frequency=600:duration=3", "-metadata", f"title={title}",
                    "-metadata", "artist=Tagger", "-metadata", "album=" + rel.split("/")[0].capitalize(), "-metadata", f"genre={genre}",
                    os.path.join(MUSIC, rel)], check=True)
    os.utime(os.path.join(MUSIC, rel), (time.time() + 5, time.time() + 5))
    api("/api/library/scan", {})
    time.sleep(2.5)


albums = {a["title"]: a for a in get("/api/albums")}
mixed, calm = albums["Mixed"], albums["Calm"]
mtracks = get(f"/api/albums/{mixed['id']}")["tracks"]
t1, t2 = mtracks[0]["id"], mtracks[1]["id"]

# genres → tags
C = cats()
check("built-in categories", C["Genre"]["kind"] == "genre" and C["Other"]["kind"] == "other", C)
GENRE, OTHER = C["Genre"]["id"], C["Other"]["id"]
T = tags()
check("genres became tags in Genre", {"Rock", "Pop", "Jazz"} <= set(T) and all(T[n]["genre"] and T[n]["category_id"] == GENRE for n in ("Rock", "Pop", "Jazz")), list(T))
check("case variants share one tag", sum(1 for n in T if n.lower() == "ambient") == 1, list(T))
check("counts: Ambient on 1 album / 2 tracks", T.get("Ambient", T.get("ambient", {})).get("albums") == 1 and T.get("Ambient", T.get("ambient", {})).get("tracks") == 2)
it = get(f"/api/tags/of/album/{mixed['id']}")
check("album has its tracks' genres", names(it["tags"]) == ["Jazz", "Pop", "Rock"] and all(t["auto"] for t in it["tags"]), it["tags"])
check("per-track tags listed", names(it["tracks"][str(t2)]) == ["Jazz"] and names(it["tracks"][str(t1)]) == ["Pop", "Rock"], it["tracks"])

# user tags
code, road = api("/api/tags", {"name": "Road trip", "color": "#e07a2f"})
check("create tag (in Other by default)", code == 200 and road["color"] == "#e07a2f" and not road["genre"] and road["category_id"] == OTHER, (code, road))
check("duplicate name refused", api("/api/tags", {"name": "road TRIP"})[0] == 400)
check("bad colour refused", api("/api/tags", {"name": "X", "color": "red"})[0] == 400)
code, r = api(f"/api/tags/of/album/{mixed['id']}", {"id": road["id"]})
check("tag an album", code == 200 and "Road trip" in names(r["tags"]) and not next(t for t in r["tags"] if t["name"] == "Road trip")["auto"])
api(f"/api/tags/of/track/{t2}", {"id": road["id"]})
code, pl = api("/api/playlists", {"name": "Evening"})
code, r = api(f"/api/tags/of/playlist/{pl['id']}", {"name": "Chill"})
check("tag a playlist with a new name (creates the tag)", code == 200 and names(r["tags"]) == ["Chill"] and "Chill" in tags())
items = get(f"/api/tags/{road['id']}")
check("tag page: 1 album, 1 track", [a["title"] for a in items["albums"]] == ["Mixed"] and [t["id"] for t in items["tracks"]] == [t2], items)
check("tag counts", tags()["Road trip"]["albums"] == 1 and tags()["Road trip"]["tracks"] == 1 and tags()["Chill"]["playlists"] == 1)

# per-item removal of a genre tag
jazz = tags()["Jazz"]["id"]
code, r = api(f"/api/tags/of/album/{mixed['id']}/{jazz}", method="DELETE")
check("genre tag removed from the album only", "Jazz" not in names(r["tags"]) and names(get(f"/api/tags/of/track/{t2}")["tags"]) == ["Jazz", "Road trip"], r["tags"])
code, r = api(f"/api/tags/of/album/{mixed['id']}", {"id": jazz})
check("and added back", "Jazz" in names(r["tags"]))

# central management survives rescans
rock = tags()["Rock"]["id"]
code, r = api(f"/api/tags/{rock}", {"name": "Rock & Roll"}, "PATCH")
check("rename", code == 200 and r["name"] == "Rock & Roll", r)
check("rename onto an existing name refused", api(f"/api/tags/{rock}", {"name": "jazz"}, "PATCH")[0] == 400)
rewrite("mixed/01.flac", "Rock; Pop", "Mixed 1")
T = tags()
check("renamed genre tag kept after rescan", "Rock" not in T and T["Rock & Roll"]["tracks"] == 1, list(T))
code, r = api(f"/api/tags/{T['Pop']['id']}/merge", {"into": rock})
check("merge Pop into Rock & Roll", code == 200 and "Pop" not in tags() and names(get(f"/api/tags/of/track/{t1}")["tags"]) == ["Rock & Roll"])
rewrite("mixed/01.flac", "Pop", "Mixed 1")
T = tags()
check("merged genre stays merged after rescan", "Pop" not in T and T["Rock & Roll"]["tracks"] == 1, list(T))
amb = next(t for n, t in T.items() if n.lower() == "ambient")
check("delete tag", api(f"/api/tags/{amb['id']}", method="DELETE")[0] == 204)
rewrite("calm/01.flac", "Ambient", "Calm 1")
check("deleted genre doesn't come back on rescan", not any(n.lower() == "ambient" for n in tags()), list(tags()))
code, r = api("/api/tags", {"name": "Ambient"})
check("re-creating it brings the genre back", code == 200 and r["albums"] == 1 and r["tracks"] == 2, r)
code, r = api(f"/api/tags/{road['id']}", {"color": None}, "PATCH")
check("clear colour", code == 200 and r["color"] is None, r)

# categories
code, mood = api("/api/tags/categories", {"name": "Mood", "color": "#6f61d9"})
check("create category", code == 200 and mood["name"] == "Mood" and mood["kind"] is None, (code, mood))
check("duplicate category refused", api("/api/tags/categories", {"name": "mood"})[0] == 400)
order = [c["name"] for c in get("/api/tags/categories")]
check("new categories sit between Genre and Other", order[0] == "Genre" and order[-1] == "Other" and "Mood" in order, order)
code, r = api(f"/api/tags/of/album/{calm['id']}", {"name": "Calm", "category_id": mood["id"]})
check("tag in a category, created from the item", code == 200 and any(t["name"] == "Calm" and t["category_id"] == mood["id"] for t in r["tags"]), r)
code, other_calm = api("/api/tags", {"name": "Calm"})
check("same name allowed in another category", code == 200 and other_calm["category_id"] == OTHER)
check("same name in the same category refused", api("/api/tags", {"name": "calm", "category_id": mood["id"]})[0] == 400)
jazz = tags()["Jazz"]["id"]
code, r = api(f"/api/tags/{jazz}", {"category_id": mood["id"]}, "PATCH")
check("move a genre tag to Mood", code == 200 and r["category_id"] == mood["id"], r)
rewrite("mixed/02.flac", "Jazz", "Mixed 2")
J = [t for t in get("/api/tags") if t["name"] == "Jazz"]
check("moved genre tag still gets the genre after rescan", len(J) == 1 and J[0]["category_id"] == mood["id"] and J[0]["tracks"] == 1, J)
code, r = api(f"/api/tags/categories/{mood['id']}", {"name": "Moods"}, "PATCH")
check("rename category", code == 200 and r["name"] == "Moods")
check("built-in category can't be deleted", api(f"/api/tags/categories/{GENRE}", method="DELETE")[0] == 400)
check("delete category", api(f"/api/tags/categories/{mood['id']}", method="DELETE")[0] == 204)
T = [t for t in get("/api/tags") if t["name"] in ("Calm", "Jazz")]
check("its tags moved to Other (same names merged)", sorted((t["name"], t["category_id"]) for t in T) == [("Calm", OTHER), ("Jazz", OTHER)]
      and next(t for t in T if t["name"] == "Calm")["albums"] == 1, T)

# genres from MusicBrainz for albums without genres in their files
albums = {a["title"]: a for a in get("/api/albums")}
def wait_tags(album, want, t=40):
    end = time.time() + t
    while time.time() < end:
        got = names(get(f"/api/tags/of/album/{albums[album]['id']}")["tags"])
        if got == want:
            return got
        time.sleep(1)
    return names(get(f"/api/tags/of/album/{albums[album]['id']}")["tags"])
got = wait_tags("Quiet", ["Dream Pop", "Shoegaze"])
check("MusicBrainz genres on an album without file genres", got == ["Dream Pop", "Shoegaze"], got)
q = get(f"/api/tags/of/album/{albums['Quiet']['id']}")
check("as automatic tags in Genre, on its tracks too", all(t["auto"] and t["category_id"] == GENRE for t in q["tags"])
      and all(names(v) == ["Dream Pop", "Shoegaze"] for v in q["tracks"].values()) and len(q["tracks"]) == 2, q)
got = wait_tags("Obscure", ["Post-Rock"])
check("falls back to the artist's genres", got == ["Post-Rock"], got)
time.sleep(3)
log = [json.loads(l) for l in open(MBLOG)]
searched = sorted({l["query"].split('"')[1] for l in log if l["query"]})
check("only albums without file genres are looked up", searched == ["Obscure", "Quiet", "Unknown"], searched)
check("Hearth User-Agent sent", all(l["ua"].startswith("Hearth/") for l in log), {l["ua"] for l in log})
check("not found: no tags", names(get(f"/api/tags/of/album/{albums['Unknown']['id']}")["tags"]) == [])

# play a tag
zone = get("/api/zones")[0]["id"]
code, r = api(f"/api/zones/{zone}/queue", {"tag_id": tags()["Ambient"]["id"], "mode": "replace"})
check("play a tag", code == 200 and r["queued"] == 2, (code, r))
api(f"/api/zones/{zone}/control", {"action": "stop"})

# playlist deletion removes its links; unknown kinds are refused
api(f"/api/playlists/{pl['id']}", method="DELETE")
check("deleted playlist drops its tags", tags()["Chill"]["playlists"] == 0)
check("unknown kind refused", api("/api/tags/of/artist/1", {"name": "x"})[0] == 400)
check("unknown tag 404", api("/api/tags/99999")[0] == 404)
print(json.dumps({"ok": ok, "fail": fail}))
