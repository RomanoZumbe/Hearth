"""Ripping and recording plan, phase 1: the review inbox and FLAC files.

Drafts are made of generated tones through a test-only route (HEARTH_TEST_DRAFTS=1). Checked:
- the FLAC files: `flac -t` (the reference decoder, which also checks the MD5 written into
  them), ffmpeg's audio compared with the MD5, the STREAMINFO (rate, depth, length);
- editing (album, tracks, kept or not), the cover (upload, refused junk), preview audio with a
  byte range, "Fill from MusicBrainz" (a fake MusicBrainz and Cover Art Archive);
- importing: the files at `Album artist/Album/NN Title.flac` with their tags and embedded cover
  (ffprobe), the draft and its staging folder gone, the album in the library after the scan;
- an existing album folder (409, then a new " (2)" folder or added to it), a set of two discs
  ("Disc N" folders), a compilation ("Various Artists"), unsafe characters, the naming pattern;
- discarding; refusals (no album name, nothing kept);
- who may: admins; users only when allowed; never listeners.
argv: the music folder (a private copy), the staging folder."""
import hashlib, json, os, struct, subprocess, sys, time, urllib.error, urllib.request

B = os.environ.get("HEARTH_URL", "http://127.0.0.1:9350")
MUSIC, STAGING = sys.argv[1], sys.argv[2]
ok = fail = 0


def check(name, cond, info=""):
    global ok, fail
    ok, fail = (ok + 1, fail) if cond else (ok, fail + 1)
    print("PASS" if cond else "FAIL", name, "" if cond else info, flush=True)


def call(method, path, body=None, data=None, cookie=None, headers=None):
    hd = dict(headers or {})
    if body is not None:
        data, hd["content-type"] = json.dumps(body).encode(), "application/json"
    if cookie:
        hd["cookie"] = cookie
    r = urllib.request.Request(B + path, method=method, data=data, headers=hd)
    try:
        with urllib.request.urlopen(r, timeout=60) as res:
            return res.status, res.read(), res.headers
    except urllib.error.HTTPError as e:
        return e.code, e.read(), e.headers


def j(method, path, body=None, cookie=None):
    st, raw, _ = call(method, path, body, cookie=cookie)
    try:
        return st, json.loads(raw) if raw else None
    except ValueError:
        return st, raw.decode(errors="replace")


def streaminfo(path):
    b = open(path, "rb").read(42)
    v = int.from_bytes(b[18:26], "big")
    return {"rate": v >> 44, "channels": ((v >> 41) & 7) + 1, "bits": ((v >> 36) & 31) + 1, "samples": v & 0xFFFFFFFFF, "md5": b[26:42].hex()}


def tags(path):
    out = subprocess.run(["ffprobe", "-v", "error", "-show_entries", "format_tags:stream=codec_type,codec_name", "-of", "json", path], capture_output=True, text=True).stdout
    d = json.loads(out)
    return {k.lower(): v for k, v in d.get("format", {}).get("tags", {}).items()}, [s["codec_type"] for s in d.get("streams", [])]


def make(**kw):
    st, d = j("POST", "/api/drafts/test", kw)
    assert st == 200, (st, d)
    return d


PNG = bytes.fromhex("89504e470d0a1a0a0000000d4948445200000001000000010806000000" "1f15c4890000000d49444154789c6300010000050001" "0d0a2db40000000049454e44ae426082")

# ---- a draft and its files
d = make(source="Turntable, test", tracks=[{"seconds": 2, "freq": 440}, {"seconds": 1.5, "freq": 660}, {"seconds": 1, "freq": 880, "incomplete": True}])
did = d["id"]
check("a draft: three tracks, CD quality, lengths, the last one marked incomplete",
      len(d["tracks"]) == 3 and [t["duration_ms"] for t in d["tracks"]] == [2000, 1500, 1000] and all(t["rate"] == 44100 and t["bits"] == 16 and t["channels"] == 2 for t in d["tracks"]) and d["tracks"][2]["incomplete"] and d["state"] == "ready" and d["source"] == "Turntable, test", d)
files = [os.path.join(STAGING, str(did), t["file"]) for t in d["tracks"]]
check("…its FLAC files in the staging folder", all(os.path.isfile(f) for f in files), files)
si = streaminfo(files[0])
check("…STREAMINFO: 44.1 kHz, 16 bit, stereo, 88200 samples, an MD5", si["rate"] == 44100 and si["bits"] == 16 and si["channels"] == 2 and si["samples"] == 88200 and si["md5"] != "0" * 32, si)
t = [subprocess.run(["flac", "-t", "-s", f], capture_output=True, text=True) for f in files]
check("…the reference decoder (flac -t) passes every file, MD5 included", all(r.returncode == 0 for r in t), [r.stderr for r in t])
pcm = subprocess.run(["ffmpeg", "-v", "error", "-i", files[0], "-f", "s16le", "-"], capture_output=True).stdout
check("…ffmpeg's audio has that MD5", hashlib.md5(pcm).hexdigest() == si["md5"] and len(pcm) == 88200 * 4)
seek = subprocess.run(["metaflac", "--list", "--block-type=SEEKTABLE", files[0]], capture_output=True, text=True).stdout
check("…a seek table", "SEEKTABLE" in seek and "sample_number=0" in seek, seek[:300])

# ---- the list, editing
st, lst = j("GET", "/api/drafts")
check("the list: the draft with its track count and length, no track list", st == 200 and lst["drafts"][0]["id"] == did and lst["drafts"][0]["track_count"] == 3 and lst["drafts"][0]["duration_ms"] == 4500 and "tracks" not in lst["drafts"][0], lst)
tid = [x["id"] for x in d["tracks"]]
st, e = j("PUT", f"/api/drafts/{did}", {"album": "Tones LP", "album_artist": "Tone Band", "year": 2020, "genre": "Ambient", "tracks": [{"id": tid[0], "title": "First"}, {"id": tid[2], "keep": False}]})
check("editing: album fields, a track's title, a track left out", st == 200 and e["album"] == "Tones LP" and e["year"] == 2020 and e["tracks"][0]["title"] == "First" and not e["tracks"][2]["keep"] and e["duration_ms"] == 3500, e)
check("…where it would go: Tone Band/Tones LP/01 First.flac, 02 Track 2.flac", e["target"]["folder"] == "Tone Band/Tones LP" and e["target"]["files"] == ["Tone Band/Tones LP/01 First.flac", "Tone Band/Tones LP/02 Track 2.flac"], e["target"])
check("…a year needs four digits; numbers 1-999", j("PUT", f"/api/drafts/{did}", {"year": 99})[0] == 400 and j("PUT", f"/api/drafts/{did}", {"tracks": [{"id": tid[0], "number": 0}]})[0] == 400)
check("…a track of another draft is refused", j("PUT", f"/api/drafts/{did}", {"tracks": [{"id": 999999, "title": "x"}]})[0] == 404)

# ---- cover, preview
st, _, _ = call("PUT", f"/api/drafts/{did}/cover", data=b"not a picture", headers={"content-type": "image/png"})
check("a cover that isn't a picture is refused", st == 400)
st, raw, _ = call("PUT", f"/api/drafts/{did}/cover", data=PNG, headers={"content-type": "image/png"})
st2, img, h = call("GET", f"/api/drafts/{did}/cover")
check("uploading a cover; it's served", st == 200 and st2 == 200 and img == PNG and h["content-type"] == "image/png" and j("GET", f"/api/drafts/{did}")[1]["cover"])
st, raw, h = call("GET", f"/api/drafts/{did}/tracks/{tid[0]}/audio", headers={"range": "bytes=0-3"})
check("preview: the track's audio, with byte ranges", st == 206 and raw == b"fLaC" and h["content-type"] == "audio/flac", (st, raw[:8]))

# ---- MusicBrainz
d2 = make(tracks=[{"seconds": 1}, {"seconds": 1}, {"seconds": 1}])
st, m = j("POST", f"/api/drafts/{d2['id']}/musicbrainz", {"release": "rel-tones"})
check("Fill from MusicBrainz: album, artist, year, titles, numbers, recording ids, the release id", st == 200 and m["album"] == "Tones LP" and m["album_artist"] == "Tone Band" and m["year"] == 2020
      and [x["title"] for x in m["tracks"]] == ["Song One", "Song Two", "Song Three"] and [x["number"] for x in m["tracks"]] == [1, 2, 3] and m["tracks"][0].get("mb_recording") == "rec-1" and m["mb_release"] == "rel-tones" and m["matched"] == 3, m)
check("…and the genres of its release group", m["genre"] == "Ambient; Drone", m["genre"])
check("…and the release's cover from the Cover Art Archive", m["cover"] and call("GET", f"/api/drafts/{d2['id']}/cover")[0] == 200)

# ---- import
st, imp = j("POST", f"/api/drafts/{did}/import")
dest = os.path.join(MUSIC, "Tone Band", "Tones LP")
check("import: the kept tracks in Tone Band/Tones LP", st == 200 and sorted(os.listdir(dest)) == ["01 First.flac", "02 Track 2.flac"] and imp["folder"] == "Tone Band/Tones LP", (st, imp, os.listdir(dest) if os.path.isdir(dest) else None))
tg, streams = tags(os.path.join(dest, "01 First.flac"))
check("…tags in the files: title, artist, album, album artist, number/total, year, genre", tg.get("title") == "First" and tg.get("artist") == "Tone Band" and tg.get("album") == "Tones LP" and tg.get("album_artist", tg.get("albumartist")) == "Tone Band"
      and tg.get("track", "").split("/")[0] in ("1", "01") and tg.get("date") == "2020" and tg.get("genre") == "Ambient", tg)
check("…the cover embedded", "video" in streams, streams)
check("…still a good FLAC file", subprocess.run(["flac", "-t", "-s", os.path.join(dest, "01 First.flac")]).returncode == 0)
check("…the draft and its staging folder are gone", j("GET", f"/api/drafts/{did}")[0] == 404 and not os.path.exists(os.path.join(STAGING, str(did))))
found = False
for _ in range(50):
    if any(a["title"] == "Tones LP" for a in j("GET", "/api/albums")[1]):
        found = True
        break
    time.sleep(0.2)
check("…a scan put the album in the library", found)
alb = next((a for a in j("GET", "/api/albums")[1] if a["title"] == "Tones LP"), None)
o = j("GET", f"/api/albums/{alb['id']}")[1]["origin"] if alb else None
check("…and the library knows how it came: imported in Review, from where, when", o and o["kind"] == "import" and o["source"] == "Turntable, test" and o["added_at"] > 0 and not o.get("mixed"), o)
tid0 = j("GET", f"/api/albums/{alb['id']}")[1]["tracks"][0]["id"] if alb else 0
to = j("GET", f"/api/tracks/{tid0}/details")[1].get("origin")
check("…per track too (track details)", to and to["kind"] == "import" and to["detail"].get("drafted"), to)
check("…and in the file's tags (HEARTH_ORIGIN)", tg.get("hearth_origin", "").startswith("import; Turntable, test; "), tg)
q = j("GET", "/api/query?q=origin:import")[1]
check("…searchable: origin:import", {t["album"] for t in q.get("tracks", [])} == {"Tones LP"}, q)

# ---- files added outside Hearth
od = os.path.join(MUSIC, "Outside Band", "Outside Album")
os.makedirs(od)
subprocess.run(["ffmpeg", "-loglevel", "error", "-f", "lavfi", "-i", "sine=frequency=500:duration=1", "-metadata", "title=Outside", "-metadata", "artist=Outside Band", "-metadata", "album=Outside Album", os.path.join(od, "01.flac")], check=True)
call("POST", "/api/library/scan", {})
oa = None
for _ in range(50):
    oa = next((a for a in j("GET", "/api/albums")[1] if a["title"] == "Outside Album"), None)
    if oa:
        break
    time.sleep(0.2)
oo = j("GET", f"/api/albums/{oa['id']}")[1]["origin"] if oa else None
check("files put into the music folder by other means: “added as files”", oo and oo["kind"] == "files", oo)
check("…searchable: origin:files finds them, not the imported album", {t["album"] for t in j("GET", "/api/query?q=origin:files")[1]["tracks"]} == {"Outside Album"})

# ---- an existing album folder
st, c = j("POST", f"/api/drafts/{d2['id']}/import")
check("the album folder exists: 409 naming it, nothing moved", st == 409 and c["folder"] == "Tone Band/Tones LP" and j("GET", f"/api/drafts/{d2['id']}")[0] == 200, (st, c))
st, imp = j("POST", f"/api/drafts/{d2['id']}/import", {"conflict": "new"})
check("…a new folder: Tones LP (2)", st == 200 and imp["folder"] == "Tone Band/Tones LP (2)" and sorted(os.listdir(dest + " (2)")) == ["01 Song One.flac", "02 Song Two.flac", "03 Song Three.flac"], (st, imp))
tg, _ = tags(os.path.join(dest + " (2)", "01 Song One.flac"))
check("…with the MusicBrainz ids in the tags", tg.get("musicbrainz_albumid") == "rel-tones" and tg.get("musicbrainz_trackid") == "rec-1", tg)
d3 = make(album="Tones LP", album_artist="Tone Band", tracks=[{"title": "First", "seconds": 1}, {"title": "Bonus", "seconds": 1}])
d3t = d3["tracks"]
j("PUT", f"/api/drafts/{d3['id']}", {"tracks": [{"id": d3t[0]["id"], "number": 1}, {"id": d3t[1]["id"], "number": 3}]})
st, imp = j("POST", f"/api/drafts/{d3['id']}/import", {"conflict": "add"})
check("…or added to it; a file name that's taken gets (2)", st == 200 and sorted(os.listdir(dest)) == ["01 First (2).flac", "01 First.flac", "02 Track 2.flac", "03 Bonus.flac"], (st, imp, os.listdir(dest)))

# ---- discs, compilations, names
d4 = make(album="Big Set", album_artist="Set Band", tracks=[{"title": "A", "seconds": 1}, {"title": "B", "seconds": 1}])
t4 = d4["tracks"]
st, e = j("PUT", f"/api/drafts/{d4['id']}", {"tracks": [{"id": t4[0]["id"], "number": 1, "disc_no": 1}, {"id": t4[1]["id"], "number": 1, "disc_no": 2}]})
check("two discs: Disc 1 and Disc 2 folders", e["target"]["files"] == ["Set Band/Big Set/Disc 1/01 A.flac", "Set Band/Big Set/Disc 2/01 B.flac"] and e["target"]["folder"] == "Set Band/Big Set", e["target"])
st, imp = j("POST", f"/api/drafts/{d4['id']}/import")
tg, _ = tags(os.path.join(MUSIC, "Set Band/Big Set/Disc 2/01 B.flac"))
check("…imported so, disc 2 of 2 in the tags", st == 200 and tg.get("disc", "").startswith("2"), (st, tg))
d5 = make(album="Mixed Bag", tracks=[{"title": "One", "artist": "Alpha", "seconds": 1}, {"title": "Two", "artist": "Beta", "seconds": 1}])
check("different artists and no album artist: a compilation under Various Artists", d5["target"]["folder"] == "Various Artists/Mixed Bag" and d5["target"]["compilation"], d5["target"])
st, imp = j("POST", f"/api/drafts/{d5['id']}/import")
tg, _ = tags(os.path.join(MUSIC, "Various Artists/Mixed Bag/01 One.flac"))
check("…tagged as a compilation, each track with its artist", st == 200 and tg.get("artist") == "Alpha" and tg.get("album_artist", tg.get("albumartist")) == "Various Artists" and tg.get("compilation") == "1", tg)
d6 = make(album="Live: AC/DC?", album_artist="..Dots", tracks=[{"title": 'Say "Hi" <now>', "seconds": 1}])
check("unsafe characters in names are replaced", d6["target"]["files"] == ["Dots/Live_ AC_DC_/01 Say _Hi_ _now_.flac"], d6["target"])

# ---- the naming pattern
st, s = j("GET", "/api/settings/import")
check("import settings: the music folders, the default pattern", st == 200 and s["settings"]["pattern"] == "{albumartist}/{album}/{track} {title}" and s["music_dirs"] == [MUSIC] and s["free"] > 0, s)
check("…a pattern without title or track is refused, and one going up a folder",
      j("PUT", "/api/settings/import", {"pattern": "{albumartist}/{album}"})[0] == 400 and j("PUT", "/api/settings/import", {"pattern": "../{title}"})[0] == 400)
check("…a music folder that isn't one is refused", j("PUT", "/api/settings/import", {"music_dir": "/tmp", "pattern": "{title}"})[0] == 400)
st, _ = j("PUT", "/api/settings/import", {"pattern": "{albumartist}/{year} - {album}/{track} - {title}", "folder_cover": True})
d7 = make(album="Patterned", album_artist="P Band", year=1999, tracks=[{"title": "Only", "seconds": 1}])
check("…a new pattern: P Band/1999 - Patterned/01 - Only.flac", st == 200 and d7["target"]["files"] == ["P Band/1999 - Patterned/01 - Only.flac"], d7["target"])
call("PUT", f"/api/drafts/{d7['id']}/cover", data=PNG, headers={"content-type": "image/png"})
st, _ = j("POST", f"/api/drafts/{d7['id']}/import")
check("…and the cover in the folder too, when asked", st == 200 and open(os.path.join(MUSIC, "P Band/1999 - Patterned/cover.png"), "rb").read() == PNG)
j("PUT", "/api/settings/import", {"pattern": "{albumartist}/{album}/{track} {title}"})

# ---- refusals, discarding
d8 = make(tracks=[{"seconds": 1}])
check("importing without an album name is refused", j("POST", f"/api/drafts/{d8['id']}/import")[0] == 400)
j("PUT", f"/api/drafts/{d8['id']}", {"album": "X", "tracks": [{"id": d8["tracks"][0]["id"], "keep": False}]})
st, r = j("POST", f"/api/drafts/{d8['id']}/import")
check("…and with nothing kept", st == 400 and "kept" in r["error"], r)
st, _ = j("DELETE", f"/api/drafts/{d8['id']}")
check("discarding: gone, files too", st == 204 and j("GET", f"/api/drafts/{d8['id']}")[0] == 404 and not os.path.exists(os.path.join(STAGING, str(d8["id"]))))
check("…twice: 404", j("DELETE", f"/api/drafts/{d8['id']}")[0] == 404)
j("DELETE", f"/api/drafts/{d6['id']}")

# ---- who may
_, _, h = call("POST", "/api/setup", {"name": "Admin", "password": "admin-pass-1"})
admin = h.get("set-cookie").split(";")[0]
for n, role in [("Uma", "user"), ("Leo", "listener")]:
    j("POST", "/api/users", {"name": n, "role": role, "password": f"{n.lower()}-pass-1"}, cookie=admin)
login = lambda n: call("POST", "/api/login", {"name": n, "password": f"{n.lower()}-pass-1"})[2].get("set-cookie").split(";")[0]
uma, leo = login("Uma"), login("Leo")
st, r = j("GET", "/api/drafts", cookie=uma)
check("with accounts: a user may not see the inbox by default (it says why)", st == 403 and r.get("need") == "import", (st, r))
check("…an admin may", j("GET", "/api/drafts", cookie=admin)[0] == 200 and "import" in j("GET", "/api/me", cookie=admin)[1]["can"])
_, perm = j("GET", "/api/permissions", cookie=admin)
perm["matrix"]["user"] = sorted(set(perm["matrix"]["user"]) | {"import"})
st, _ = j("PUT", "/api/permissions", perm["matrix"], cookie=admin)
check("…allowed for users: Uma may", st == 200 and j("GET", "/api/drafts", cookie=uma)[0] == 200 and "import" in j("GET", "/api/me", cookie=uma)[1]["can"], (st, perm))
check("…a listener never by default", j("GET", "/api/drafts", cookie=leo)[0] == 403 and j("DELETE", f"/api/drafts/{d7['id']}", cookie=leo)[0] == 403)
check("…import settings: admins only", j("PUT", "/api/settings/import", {"pattern": "{title}"}, cookie=uma)[0] == 403)

print(json.dumps({"ok": ok, "fail": fail}))
