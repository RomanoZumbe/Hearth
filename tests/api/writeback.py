"""Metadata plan phase 4: "Write to files". Only when asked: the plan shows what goes where and
writes nothing; writing puts only the edited fields into the tags (FLAC, MP3, M4A, Ogg), keeps
every other tag, clears the written edits and reads the files again. An album's own cover goes
into its folder (cover.png/.jpg, an existing one only replaced when asked) or into the files.
Read-only folders are reported per file and keep their edits. Files nobody edited stay untouched.
All of this runs on a private copy of the test music. Tags are checked with ffprobe.
argv: the copy's music folder."""
import hashlib, json, os, stat, subprocess, sys, time, urllib.error, urllib.request

B = os.environ.get("HEARTH_URL", "http://127.0.0.1:9350")
MUSIC = sys.argv[1]
ok = fail = 0


def check(name, cond, info=""):
    global ok, fail
    ok, fail = (ok + 1, fail) if cond else (ok, fail + 1)
    print("PASS" if cond else "FAIL", name, "" if cond else info, flush=True)


def call(method, path, body=None, data=None):
    hd = {}
    if body is not None:
        data, hd["content-type"] = json.dumps(body).encode(), "application/json"
    r = urllib.request.Request(B + path, method=method, data=data, headers=hd)
    try:
        with urllib.request.urlopen(r, timeout=60) as res:
            return res.status, res.read()
    except urllib.error.HTTPError as e:
        return e.code, e.read()


def j(method, path, body=None):
    st, raw = call(method, path, body)
    try:
        return st, json.loads(raw) if raw else None
    except ValueError:
        return st, raw.decode(errors="replace")


def probe(path):
    out = subprocess.run(["ffprobe", "-v", "error", "-show_format", "-show_streams", "-of", "json", path], capture_output=True, text=True).stdout
    d = json.loads(out)
    tags = {k.lower(): v for k, v in d.get("format", {}).get("tags", {}).items()}
    for s in d.get("streams", []):  # Ogg keeps its comments on the stream
        tags.update({k.lower(): v for k, v in s.get("tags", {}).items() if k.lower() not in tags})
    pics = [s for s in d.get("streams", []) if s.get("disposition", {}).get("attached_pic")]
    return tags, pics


def digest(path):
    with open(path, "rb") as f:
        return hashlib.sha256(f.read()).hexdigest()


def album(title):
    return next((a for a in j("GET", "/api/albums")[1] if a["title"] == title), None)


def tracks_of(title):
    a = album(title)
    return a, j("GET", f"/api/albums/{a['id']}")[1]


def path_of(rel):
    return os.path.join(MUSIC, rel)


untouched = {p: digest(path_of(p)) for p in ["a2/01.flac", "a2/02.flac"]}

# FLAC album: edit, plan, write
a1, d1 = tracks_of("First Light")
t1, t2, t3 = d1["tracks"]
j("PATCH", f"/api/tracks/{t1['id']}/meta", {"set": {"title": "Dawn"}})
j("PATCH", f"/api/albums/{a1['id']}/meta", {"set": {"year": 2024}})
before = {p: digest(path_of(p)) for p in ["a1/01.flac", "a1/02.flac", "a1/03.flac"]}
ids = [t["id"] for t in d1["tracks"]]
st, plan = j("POST", "/api/tracks/write/plan", {"ids": ids, "album_id": a1["id"]})
f1 = next((f for f in plan["files"] if f["id"] == t1["id"]), None)
check("the plan lists each edited file with the fields it would write", st == 200 and len(plan["files"]) == 3 and f1 and f1["file"] == "01.flac" and f1["fields"] == {"title": "Dawn", "year": 2024} and not f1.get("problem"), plan)
check("…no cover part without an own cover", plan.get("cover") is None, plan.get("cover"))
check("…and nothing was written", all(digest(path_of(p)) == h for p, h in before.items()))

st, rep = j("POST", "/api/tracks/write", {"ids": ids, "album_id": a1["id"]})
check("written: 3 files, no failures", st == 200 and rep["written"] == 3 and rep["failed"] == 0, rep)
tags, _ = probe(path_of("a1/01.flac"))
check("…the FLAC file has the new title and year", tags.get("title") == "Dawn" and tags.get("date", "").startswith("2024"), tags)
check("…its other tags are kept (artist, album, genre, track)", tags.get("artist") == "Test Band" and tags.get("album") == "First Light" and tags.get("genre") == "Ambient" and tags.get("track", "").split("/")[0] == "1", tags)
tags2, _ = probe(path_of("a1/02.flac"))
check("…the other tracks got the year, kept their titles", tags2.get("title") == "Tone 2" and tags2.get("date", "").startswith("2024"), tags2)
a1b, d1b = tracks_of("First Light")
check("…the edits are cleared: the library reads it all from the files now", d1b["edits"] == {} and d1b["album"]["year"] == 2024 and d1b["tracks"][0]["title"] == "Dawn", (d1b["edits"], d1b["album"]))
check("files nobody edited stay untouched", all(digest(path_of(p)) == h for p, h in untouched.items()))

# MP3, M4A, Ogg
for rel, title, alb_title, n in [("a3/01.mp3", "Lossy Dawn", "Compressed", 0), ("formats/01.m4a", "AAC Dawn", "Formats", 0), ("formats/02.ogg", "Vorbis Dawn", "Formats", 1)]:
    tids = [t["id"] for t in tracks_of(alb_title)[1]["tracks"]]
    tid = next(r["id"] for r in j("POST", "/api/tracks/meta/list", {"ids": tids})[1] if r["file"] == os.path.basename(rel))
    j("PATCH", f"/api/tracks/{tid}/meta", {"set": {"title": title, "track_no": 7, "genre": "Test Genre"}})
    st, rep = j("POST", "/api/tracks/write", {"ids": [tid]})
    tags, _ = probe(path_of(rel))
    check(f"{rel.rsplit('.', 1)[1].upper()}: title, number and genre written", st == 200 and rep["written"] == 1 and tags.get("title") == title and tags.get("track", "").split("/")[0] == "7" and tags.get("genre") == "Test Genre", (rep, tags))
    check(f"…artist kept", tags.get("artist") in ("MP3 Person", "Format Artist"), tags)

# the own cover into the folder
png = bytes.fromhex("89504e470d0a1a0a0000000d4948445200000001000000010802000000907753de0000000c4944415408d763f8cfc0000003010100c9fe92ef0000000049454e44ae426082")
call("PUT", f"/api/albums/{a1['id']}/cover", data=png)
st, plan = j("POST", "/api/tracks/write/plan", {"ids": ids, "album_id": a1["id"]})
check("with an own cover the plan offers it: folder, file name, whether it exists", plan["cover"] and plan["cover"]["folders"] == [{"folder": path_of("a1"), "file": "cover.png", "exists": False}] and plan["cover"]["mime"] == "image/png" and plan["files"] == [], plan)
st, rep = j("POST", "/api/tracks/write", {"ids": ids, "album_id": a1["id"], "cover": "folder"})
check("the cover written as cover.png into the folder", rep["cover"] == "folder" and open(path_of("a1/cover.png"), "rb").read() == png, rep)
st, d = j("GET", f"/api/albums/{a1['id']}")
check("…no longer an own cover; the folder image is the album's art now", d["cover"]["custom"] is False and call("GET", f"/api/albums/{a1['id']}/art")[1] == png, d["cover"])
check("…the cover.jpg already there is untouched", os.path.exists(path_of("a1/cover.jpg")))
call("PUT", f"/api/albums/{a1['id']}/cover", data=png)  # the same picture, uploaded again
st, rep = j("POST", "/api/tracks/write", {"ids": ids, "album_id": a1["id"], "cover": "folder"})
check("an existing cover.png isn't replaced unless asked", rep["cover"].startswith("skipped") and "exists" in rep["cover"] and j("GET", f"/api/albums/{a1['id']}")[1]["cover"]["custom"] is True, rep)
st, rep = j("POST", "/api/tracks/write", {"ids": ids, "album_id": a1["id"], "cover": "folder", "replace_cover": True})
check("…with 'replace' it is", rep["cover"] == "folder", rep)

# the own cover into the files (MP3 album)
a3, d3 = tracks_of("Compressed")
jpeg = bytes.fromhex("ffd8ffe000104a46494600010100000100010000ffdb004300080606070605080707070909080a0c140d0c0b0b0c1912130f141d1a1f1e1d1a1c1c20242e2720222c231c1c2837292c30313434341f27393d38323c2e333432ffc0000b080001000101011100ffc4001f0000010501010101010100000000000000000102030405060708090a0bffc400b5100002010303020403050504040000017d01020300041105122131410613516107227114328191a1082342b1c11552d1f02433627282090a161718191a25262728292a3435363738393a434445464748494a535455565758595a636465666768696a737475767778797a838485868788898a92939495969798999aa2a3a4a5a6a7a8a9aab2b3b4b5b6b7b8b9bac2c3c4c5c6c7c8c9cad2d3d4d5d6d7d8d9dae1e2e3e4e5e6e7e8e9eaf1f2f3f4f5f6f7f8f9faffda0008010100003f00fbd3ffd9")
call("PUT", f"/api/albums/{a3['id']}/cover", data=jpeg)
ids3 = [t["id"] for t in d3["tracks"]]
st, rep = j("POST", "/api/tracks/write", {"ids": ids3, "album_id": a3["id"], "cover": "embed"})
_, pics = probe(path_of("a3/02.mp3"))
check("the cover embedded into every file of the album (also those without edits)", st == 200 and rep["cover"] == "embedded" and len(pics) == 1, (rep, pics))
check("…the album's own cover is cleared (the files carry it now)", j("GET", f"/api/albums/{a3['id']}")[1]["cover"]["custom"] is False)

# a read-only folder
a4, d4 = tracks_of("Sync")
t4 = d4["tracks"][0]
j("PATCH", f"/api/tracks/{t4['id']}/meta", {"set": {"title": "Locked"}})
p4 = path_of("a4/01.flac")
h4 = digest(p4)
os.chmod(p4, 0o444)
os.chmod(path_of("a4"), 0o555)
try:
    st, plan = j("POST", "/api/tracks/write/plan", {"ids": [t4["id"]]})
    check("a read-only file: the plan says so", plan["files"][0].get("problem") and "permission" in plan["files"][0]["problem"], plan)
    st, rep = j("POST", "/api/tracks/write", {"ids": [t4["id"]]})
    check("…writing reports it per file", st == 200 and rep["written"] == 0 and rep["failed"] == 1 and rep["results"][0]["file"] == "01.flac" and rep["results"][0]["error"], rep)
    check("…the file is unchanged, the edit is kept", digest(p4) == h4 and j("GET", f"/api/tracks/{t4['id']}")[1]["title"] == "Locked")
finally:
    os.chmod(path_of("a4"), 0o755)
    os.chmod(p4, 0o644)

# a rescan agrees with everything
call("POST", "/api/library/scan")
time.sleep(0.5)
for _ in range(100):
    if not j("GET", "/api/status")[1].get("scanning"):
        break
    time.sleep(0.2)
a1c, d1c = tracks_of("First Light")
check("after a rescan the library shows what the files say", d1c["tracks"][0]["title"] == "Dawn" and d1c["album"]["year"] == 2024 and d1c["edits"] == {})
check("files nobody edited are still untouched", all(digest(path_of(p)) == h for p, h in untouched.items()))

print(json.dumps({"failures": fail, "ok": ok}, separators=(",", ":")))
