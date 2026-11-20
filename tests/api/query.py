"""Advanced search: fields, tag categories, comparisons, AND/OR/NOT, playlists, errors, playing
a search. Library: basic + info (10 tracks: First Light 3, Hi-Res Sampler 2, Compressed 2 MP3,
Sync 1, Origin of Symmetry 2)."""
import json, os, urllib.error, urllib.parse, urllib.request

B = os.environ.get("HEARTH_URL", "http://127.0.0.1:9350")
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


def q(text):
    return api("/api/query?q=" + urllib.parse.quote(text))[1]


titles = lambda r: sorted(t["title"] for t in r["tracks"])
albums = lambda r: sorted(a["title"] for a in r["albums"])
A = {a["title"]: a for a in api("/api/albums")[1]}

r = q("tone")
check("plain words", r["plain"] and titles(r) == ["Long Tone", "Tone 1", "Tone 2", "Tone 3"], titles(r))
r = q("first light")
check("plain: words anywhere, albums by name", titles(r) == ["Tone 1", "Tone 2", "Tone 3"] and albums(r) == ["First Light"], (titles(r), albums(r)))
check("plain: lowercase and/or are words", "error" not in q("rock and roll"))
r = q('artist:"test band"')
check("artist:", titles(r) == ["Tone 1", "Tone 2", "Tone 3"] and not r["plain"] and [a["name"] for a in r["artists"]] == ["Test Band"], r.get("artists"))
check("album:", titles(q("album:sampler")) == ["Hi-Res 1", "Hi-Res 2"])
check("title: with = (exact)", titles(q('title:="tone 1"')) == ["Tone 1"] and titles(q("title:tone")) == ["Long Tone", "Tone 1", "Tone 2", "Tone 3"])
check("format:", titles(q("format:mp3")) == ["Lossy 1", "Lossy 2"] and q("format:flac")["total_tracks"] == 8)
check("is:hires and rate:", titles(q("is:hires")) == ["Hi-Res 1", "Hi-Res 2"] and titles(q("rate:>48k")) == ["Hi-Res 1", "Hi-Res 2"] and titles(q("rate:48k")) == ["Long Tone"])
check("bits:", titles(q("bits:24")) == ["Hi-Res 1", "Hi-Res 2"])
check("is:lossy / lossless", q("is:lossy")["total_tracks"] == 2 and q("is:lossless")["total_tracks"] == 8)
check("year range and comparison", albums(q("year:2000..2010")) == ["Origin of Symmetry"] and albums(q("year:>2010")) == ["First Light"])
check("duration", titles(q("duration:>30s")) == ["Long Tone"] and q("duration:<=4s")["total_tracks"] == 7 and titles(q("duration:15s..25s")) == ["Track 1", "Track 2"])
r = q('genre:ambient OR genre:"alternative rock"')
check("genre category, OR", albums(r) == ["First Light", "Origin of Symmetry"] and r["total_tracks"] == 5, albums(r))
check("artists only for name queries", q("genre:ambient")["artists"] == [])
r = q("format:flac -genre:ambient")
check("NOT with -", albums(r) == ["Hi-Res Sampler", "Origin of Symmetry", "Sync"], albums(r))
check("NOT keyword and parentheses", q("NOT (genre:ambient OR format:mp3)")["total_tracks"] == 5)

# user categories and tags: album-level and track-level
code, mood = api("/api/tags/categories", {"name": "Mood"})
api(f"/api/tags/of/album/{A['Compressed']['id']}", {"name": "Calm", "category_id": mood["id"]})
hires_tracks = api(f"/api/albums/{A['Hi-Res Sampler']['id']}")[1]["tracks"]
api(f"/api/tags/of/track/{hires_tracks[0]['id']}", {"name": "Energetic", "category_id": mood["id"]})
check("category field for an album tag (applies to its tracks)", titles(q("mood:calm")) == ["Lossy 1", "Lossy 2"])
check("track-level tag", titles(q("mood:energetic")) == ["Hi-Res 1"] and albums(q("mood:energetic")) == ["Hi-Res Sampler"])
check("tag: any category, wildcard, ~contains", titles(q("tag:calm")) == ["Lossy 1", "Lossy 2"] and q("tag:ca*")["total_tracks"] == 2 and q("tag:~nerg")["total_tracks"] == 1)
check("tag names match whole by default", q("tag:cal")["total_tracks"] == 0)
check("is:tagged / untagged", q("is:tagged")["total_tracks"] == 8 and titles(q("is:untagged")) == ["Hi-Res 2", "Long Tone"], titles(q("is:untagged")))
check("combination", titles(q("(mood:calm OR mood:energetic) -format:mp3")) == ["Hi-Res 1"])
check("category names ignore case and spaces", q("MOOD:Calm")["total_tracks"] == 2)

# playlists: by tag / name; fields playlists don't have give no playlists
code, pl = api("/api/playlists", {"name": "Evening mix", "track_ids": [t["id"] for t in hires_tracks]})
api(f"/api/tags/of/playlist/{pl['id']}", {"name": "Calm", "category_id": mood["id"]})
check("playlist: field", titles(q("playlist:evening")) == ["Hi-Res 1", "Hi-Res 2"])
check("playlists matched by tag", [p["name"] for p in q("mood:calm")["playlists"]] == ["Evening mix"])
check("playlists matched by name", [p["name"] for p in q("evening")["playlists"]] == ["Evening mix"])
check("no playlists for track-only fields", q("format:mp3")["playlists"] == [])
api("/api/favorites", {"kind": "album", "id": A["Sync"]["id"]})
check("is:fav (album favourite)", titles(q("is:fav")) == ["Long Tone"])

# errors are reported inline with a position
r = q("(genre:rock OR mood:calm")
check("unclosed parenthesis", "error" in r and ")" in r["error"] and r["at"] == 0, r)
r = q('artist:"open')
check("unclosed quote", "quote" in r.get("error", ""), r)
check("unknown field", "unknown field" in q("colour:red").get("error", ""))
check("bad number", "isn't a number" in q("year:abc").get("error", ""))
check("bad format", "unknown format" in q("format:xyz").get("error", ""))
check("empty query", q("   ")["total_tracks"] == 0)
check("ast returned for the builder", q("genre:ambient -mood:calm")["ast"] == {"and": [{"cond": {"field": "genre", "op": "contains", "value": "ambient"}}, {"not": {"cond": {"field": "mood", "op": "contains", "value": "calm"}}}]}, q("genre:ambient -mood:calm")["ast"])

# play a search
zone = api("/api/zones")[1][0]["id"]
code, r = api(f"/api/zones/{zone}/queue", {"query": "format:flac year:>2000", "mode": "replace"})
check("play a search", code == 200 and r["queued"] == 5, (code, r))
api(f"/api/zones/{zone}/control", {"action": "stop"})
print(json.dumps({"ok": ok, "fail": fail}))
