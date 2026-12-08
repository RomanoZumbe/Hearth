"""Ripping plan, phase 4: ripping CDs on the server.

A fake drive (HEARTH_CD_DEVICES=/dev/fakesr0) plays discs written by this test: their table of
contents in cd-info's format and WAV tracks that the fake cd-paranoia "reads"; a fake `eject`
takes the disc out. Fake MusicBrainz (disc IDs) and AccurateRip answers come from files this
test writes, with the disc ID and the AccurateRip IDs and CRCs worked out here independently.
1. a known disc, every track accurate: straight into the library (bit for bit), its cover, ejected;
2. a disc several releases have: to Review, the releases offered; choosing one names it;
3. a disc MusicBrainz and AccurateRip don't know, one track with read problems: CD-Text names,
   Review; progress while ripping;
4. the known disc with a damaged track: not accurate, to Review;
5. cancelling; "review always"; not ejecting; settings checked; Rip by hand; who may.
argv: the music folder, the fake drive folder, the status folder, the disc ID folder, the
AccurateRip folder."""
import base64, hashlib, json, math, os, struct, subprocess, sys, time, urllib.error, urllib.request

B = os.environ.get("HEARTH_URL", "http://127.0.0.1:9350")
MUSIC, CD, STATUS, DISCIDS, AR = sys.argv[1:6]
DRIVE = "fakesr0"
ok = fail = 0


def check(name, cond, info=""):
    global ok, fail
    ok, fail = (ok + 1, fail) if cond else (ok, fail + 1)
    print("PASS" if cond else "FAIL", name, "" if cond else info, flush=True)


def j(method, path, body=None, cookie=None):
    hd = {"content-type": "application/json"}
    if cookie:
        hd["cookie"] = cookie
    r = urllib.request.Request(B + path, method=method, data=json.dumps(body).encode() if body is not None else None, headers=hd)
    try:
        with urllib.request.urlopen(r, timeout=30) as res:
            t = res.read()
            return res.status, (json.loads(t) if t else None), res.headers
    except urllib.error.HTTPError as e:
        t = e.read()
        try:
            return e.code, json.loads(t), e.headers
        except ValueError:
            return e.code, None, e.headers


def get(p, cookie=None):
    return j("GET", p, cookie=cookie)[1]


def wait(cond, timeout=30):
    end = time.time() + timeout
    while time.time() < end:
        v = cond()
        if v:
            return v
        time.sleep(0.2)
    return None


def drive():
    return next((d for d in get("/api/rips")["drives"] if d["id"] == DRIVE), None)


# ---- discs
def tone_pcm(freq, sectors):
    n = sectors * 588
    return b"".join(struct.pack("<hh", int(math.sin(2 * math.pi * freq * i / 44100) * 8000), int(math.sin(2 * math.pi * freq * 1.5 * i / 44100) * 6000)) for i in range(n))


def wav(pcm):
    return b"RIFF" + struct.pack("<I", 36 + len(pcm)) + b"WAVEfmt " + struct.pack("<IHHIIHH", 16, 1, 2, 44100, 44100 * 4, 4, 16) + b"data" + struct.pack("<I", len(pcm)) + pcm


def mb_id(lsns, leadout):
    s = f"{1:02X}{len(lsns):02X}{leadout + 150:08X}" + "".join(f"{(lsns[i] + 150) if i < len(lsns) else 0:08X}" for i in range(99))
    return base64.b64encode(hashlib.sha1(s.encode()).digest()).decode().replace("+", ".").replace("/", "_").replace("=", "-")


def ar_ids(lsns, leadout):
    id1 = (sum(lsns) + leadout) & 0xFFFFFFFF
    id2 = (sum(max(o, 1) * (i + 1) for i, o in enumerate(lsns)) + leadout * (len(lsns) + 1)) & 0xFFFFFFFF
    ds = lambda n: sum(int(c) for c in str(n))
    n = sum(ds((o + 150) // 75) for o in lsns)
    cddb = ((n % 255) << 24) | (((leadout + 150) // 75 - (lsns[0] + 150) // 75) << 8) | len(lsns)
    return id1, id2, cddb


def ar_crc(pcm, first, last):
    words = struct.unpack(f"<{len(pcm) // 4}I", pcm)
    n = len(words)
    start, end = (2939 if first else 0), (n - 2940 if last else n)
    v1 = v2 = 0
    for i in range(start, end):
        p = words[i] * (i + 1)
        v1 = (v1 + (p & 0xFFFFFFFF)) & 0xFFFFFFFF
        v2 = (v2 + (p & 0xFFFFFFFF) + (p >> 32)) & 0xFFFFFFFF
    return v1, v2


def cdinfo(lsns, leadout, text=None):
    lines = ["cd-info version 2.1.0", f"CD-ROM Track List (1 - {len(lsns)})", "  #: MSF       LSN    Type   Green? Copy? Channels Premphasis?"]
    for i, o in enumerate(lsns):
        lines.append(f"{i + 1:3d}: 00:00:00  {o:06d} audio  false  no    2        no")
    lines.append(f"170: 00:00:00  {leadout:06d} leadout (1 MB raw, 1 MB formatted)")
    if text:
        lines += ["CD-TEXT for Disc:", f"\tTITLE: {text[0]}", f"\tPERFORMER: {text[1]}"]
        for i, t in enumerate(text[2]):
            lines += [f"CD-TEXT for Track {i + 1:2d}:", f"\tTITLE: {t}"]
    return "\n".join(lines) + "\n"


def disc(freqs, secs, text=None, damaged=(), speed=40, ar=None, releases=None):
    """Put a disc's files in the fake drive; returns (pcm per track, MusicBrainz id, AR ids)."""
    d = os.path.join(CD, DRIVE)
    os.makedirs(d, exist_ok=True)
    for f in os.listdir(d):
        if f.endswith(".wav"):
            os.remove(os.path.join(d, f))
    sectors = [int(s * 75) for s in secs]
    lsns = [sum(sectors[:i]) for i in range(len(sectors))]
    leadout = sum(sectors)
    pcms = [tone_pcm(f, s) for f, s in zip(freqs, sectors)]
    for i, p in enumerate(pcms):
        open(os.path.join(d, f"{i + 1:02d}.wav"), "wb").write(wav(p))
    open(os.path.join(d, "cdinfo.txt"), "w").write(cdinfo(lsns, leadout, text))
    open(os.path.join(d, "damaged"), "w").write(" ".join(str(x) for x in damaged))
    open(os.path.join(d, "speed"), "w").write(str(speed))
    did, ids = mb_id(lsns, leadout), ar_ids(lsns, leadout)
    if releases is not None:
        json.dump({"releases": releases(did)}, open(os.path.join(DISCIDS, did + ".json"), "w"))
    if ar:
        rec = bytes([len(pcms)]) + struct.pack("<III", *ids)
        for i, p in enumerate(pcms):
            v1, v2 = ar_crc(p, i == 0, i == len(pcms) - 1)
            rec += bytes([ar]) + struct.pack("<II", v2 if i == 1 else v1, 0)  # track 2 matches by its v2 CRC
        open(os.path.join(AR, "dBAR-%03d-%08x-%08x-%08x.bin" % (len(pcms), *ids)), "wb").write(rec)
    return pcms, did, ids


def insert():
    open(os.path.join(STATUS, f"{DRIVE}.inserted"), "w").close()


def ejected():
    return not os.path.exists(os.path.join(STATUS, f"{DRIVE}.inserted"))


def take_out():
    p = os.path.join(STATUS, f"{DRIVE}.inserted")
    if os.path.exists(p):
        os.remove(p)
    wait(lambda: not drive()["disc"], 6)


def release(rid, title, artist, did, titles, recs=True):
    return {"id": rid, "title": title, "date": "2019-05-01", "country": "DE", "artist-credit": [{"name": artist, "joinphrase": ""}],
            "media": [{"position": 1, "discs": [{"id": did}], "tracks": [dict({"title": t, "position": i + 1}, **({"recording": {"id": f"{rid}-r{i + 1}"}} if recs else {})) for i, t in enumerate(titles)]}]}


st = get("/api/rips")
check("the fake drive is listed, no disc, the tools found", st["tools"] and drive() and not drive()["disc"] and drive()["enabled"] and drive()["state"] == "idle", st)
check("Rip with no disc: refused", j("POST", f"/api/rips/{DRIVE}/rip")[0] == 400)
check("settings: a read offset out of range is refused", j("PUT", "/api/settings/ripping", {"offset": 5000})[0] == 400)
check("…the defaults: review when unsure, eject, secure", get("/api/settings/ripping") == {"off": [], "review": "unsure", "eject": True, "secure": True, "offset": None}, get("/api/settings/ripping"))

# ---- 1. a known disc, every track accurate
pcms, did, ids = disc([440, 550, 660], [2, 1.5, 2.5], ar=5, releases=lambda d: [release("rel-disc", "Disc Album", "Disc Band", d, ["Uno", "Dos", "Tres"])])
insert()
dest = os.path.join(MUSIC, "Disc Band", "Disc Album")
check("a known disc rips by itself, straight into the library", wait(lambda: drive()["state"] == "done" and os.path.isdir(dest), 30), drive())
check("…the drive says so", "into Disc Band/Disc Album" in (drive()["message"] or ""), drive())
check("…its files, named by the release", sorted(os.listdir(dest)) == ["01 Uno.flac", "02 Dos.flac", "03 Tres.flac"], os.listdir(dest) if os.path.isdir(dest) else None)
same = all(subprocess.run(["ffmpeg", "-v", "error", "-i", os.path.join(dest, f), "-f", "s16le", "-"], capture_output=True).stdout == p for f, p in zip(sorted(os.listdir(dest)), pcms))
check("…bit for bit what the drive read", same)
tags = json.loads(subprocess.run(["ffprobe", "-v", "error", "-show_entries", "format_tags:stream=codec_type", "-of", "json", os.path.join(dest, "02 Dos.flac")], capture_output=True, text=True).stdout)
tg = {k.lower(): v for k, v in tags["format"].get("tags", {}).items()}
check("…tagged: title, album, year, MusicBrainz ids, the cover from the Cover Art Archive", tg.get("title") == "Dos" and tg.get("album") == "Disc Album" and tg.get("date") == "2019" and tg.get("musicbrainz_albumid") == "rel-disc"
      and tg.get("musicbrainz_trackid") == "rel-disc-r2" and "video" in [s["codec_type"] for s in tags["streams"]], tg)
check("…ejected when done", wait(ejected, 5))
check("…cd-paranoia read in secure mode (no -Z)", all("-Z" not in l for l in open(os.path.join(CD, DRIVE, "log")).read().splitlines()))
check("…a scan put it in the library", wait(lambda: any(a["title"] == "Disc Album" for a in get("/api/albums")), 15))
check("…nothing left in Review", not [d for d in get("/api/drafts")["drafts"] if d["kind"] == "rip"])
alb = next(a for a in get("/api/albums") if a["title"] == "Disc Album")
o = get(f"/api/albums/{alb['id']}")["origin"]
check("…the library knows: ripped from a CD in this drive, its disc ID, imported by Hearth itself", o["kind"] == "rip" and o["source"] == "CD in CD drive fakesr0" and o["detail"]["discid"] == did
      and o["detail"]["drive"] == "CD drive fakesr0" and o["detail"]["accuraterip"] is True and o["detail"]["imported_by"] is None, o)
t2 = get(f"/api/albums/{alb['id']}")["tracks"][1]["id"]
to = get(f"/api/tracks/{t2}/details")["origin"]
check("…per track: its AccurateRip result", to["detail"]["track"]["text"] == "accurate (confidence 5)", to)
take_out()

# ---- 2. several releases have it
pcms2, did2, _ = disc([300, 400, 500], [1, 1, 1], speed=4, releases=lambda d: [release("rel-tones", "Tones LP", "Tone Band", d, ["a", "b", "c"]), release("rel-1", "First Light (Deluxe)", "Test Band", d, ["x", "y", "z"])])
insert()
# (the job exists a moment before its first track starts: wait for that track)
seen = wait(lambda: (lambda x: x if x["state"] == "ripping" and x.get("job") and x["job"]["tracks"] == 3 and x["job"]["track"] >= 1 else None)(drive()), 10)
check("progress while ripping: track n of 3, a speed", seen and seen["job"]["track"] >= 1 and seen["job"]["draft_id"], seen)
check("…the draft shows as ripping in Review", seen and get(f"/api/drafts/{seen['job']['draft_id']}")["state"] == "ripping")
check("several releases: done, waiting in Review", wait(lambda: drive()["state"] == "done", 30) and "Review" in drive()["message"], drive())
d2 = next(d for d in get("/api/drafts")["drafts"] if d["kind"] == "rip")
d2 = get(f"/api/drafts/{d2['id']}")
check("…the releases offered, and why it waits", [r["id"] for r in d2["extra"]["releases"]] == ["rel-tones", "rel-1"] and "several releases" in (d2["problem"] or "") and d2["extra"]["discid"] == did2, d2)
check("…AccurateRip didn't know it: each track says so", all(json.loads(t["note"])["text"] == "not in AccurateRip" for t in d2["tracks"]), [t.get("note") for t in d2["tracks"]])
st, m, _ = j("POST", f"/api/drafts/{d2['id']}/musicbrainz", {"release": "rel-tones", "disc": 1})
check("…choosing one names it", st == 200 and m["album"] == "Tones LP" and [t["title"] for t in m["tracks"]] == ["Song One", "Song Two", "Song Three"], m)
j("DELETE", f"/api/drafts/{d2['id']}")
check("…ejected", wait(ejected, 5))
take_out()

# ---- 3. unknown disc, CD-Text, read problems
disc([700, 800], [1.5, 1.5], text=("Text Album", "Text Band", ["Text One", "Text Two"]), damaged=[2])
insert()
check("an unknown disc: done, in Review", wait(lambda: drive()["state"] == "done", 30), drive())
d3 = get(f"/api/drafts/{next(d for d in get('/api/drafts')['drafts'] if d['kind'] == 'rip')['id']}")
check("…named from CD-Text", d3["album"] == "Text Album" and d3["album_artist"] == "Text Band" and [t["title"] for t in d3["tracks"]] == ["Text One", "Text Two"], d3)
n2 = json.loads(d3["tracks"][1]["note"])
check("…the track with read problems says how many", n2["problems"] == 3 and "3 read problems" in n2["text"], n2)
check("…MusicBrainz didn't know it", "doesn't know" in (d3["problem"] or ""), d3["problem"])
j("DELETE", f"/api/drafts/{d3['id']}")
take_out()

# ---- 4. the known disc, a damaged track
disc([440, 550, 660], [2, 1.5, 2.5], damaged=[3], ar=5, releases=lambda d: [release("rel-disc", "Disc Album", "Disc Band", d, ["Uno", "Dos", "Tres"])])
insert()
check("the known disc with a damaged track: to Review, not into the library", wait(lambda: drive()["state"] == "done", 30) and "Review" in drive()["message"], drive())
d4 = get(f"/api/drafts/{next(d for d in get('/api/drafts')['drafts'] if d['kind'] == 'rip')['id']}")
notes = [json.loads(t["note"]) for t in d4["tracks"]]
check("…tracks 1 and 2 accurate (confidence 5, one by its v2 CRC), track 3 not", [n["accuraterip"] for n in notes] == [True, True, False] and notes[0]["confidence"] == 5 and "not every track" in (d4["problem"] or ""), notes)
j("DELETE", f"/api/drafts/{d4['id']}")
take_out()

# ---- 5. cancel; review always; no eject; Rip by hand
disc([440, 550], [8, 8], speed=1)
insert()
check("ripping…", wait(lambda: drive()["state"] == "ripping", 10))
check("cancel", j("POST", f"/api/rips/{DRIVE}/cancel")[0] == 202 and wait(lambda: drive()["state"] == "cancelled", 10), drive())
check("…the draft is gone, the disc stays in", wait(lambda: not [d for d in get("/api/drafts")["drafts"] if d["kind"] == "rip"], 5) and not ejected())
j("PUT", "/api/settings/ripping", {"review": "always", "eject": False, "secure": False, "offset": 6})
disc([440, 550, 660], [2, 1.5, 2.5], ar=5, releases=lambda d: [release("rel-disc", "Disc Album", "Disc Band", d, ["Uno", "Dos", "Tres"])])
st, _, _ = j("POST", f"/api/rips/{DRIVE}/rip")
check("Rip by hand (a disc that was in already)", st == 202)
check("review always: even a sure rip waits in Review; the disc stays in", wait(lambda: drive()["state"] == "done", 30) and "Review" in drive()["message"] and not ejected(), drive())
last = open(os.path.join(CD, DRIVE, "log")).read().splitlines()[-1]
check("…fast mode (-Z) and the read offset (-O 6)", "-Z" in last.split() and "-O 6" in last, last)
d5 = next(d for d in get("/api/drafts")["drafts"] if d["kind"] == "rip")
st, _, _ = j("POST", f"/api/rips/{DRIVE}/eject")
check("Eject", st == 202 and wait(ejected, 5))
take_out()
j("PUT", "/api/settings/ripping", {"off": [DRIVE]})
disc([440], [1])
insert()
time.sleep(3)
check("ripping off for the drive: a disc isn't ripped", drive()["state"] in ("idle", "done") and not drive()["enabled"] and not [d for d in get("/api/drafts")["drafts"] if d["kind"] == "rip" and d["id"] != d5["id"]], drive())
take_out()

# ---- who may
_, _, h = j("POST", "/api/setup", {"name": "Admin", "password": "admin-pass-1"})
admin = h.get("set-cookie").split(";")[0]
j("POST", "/api/users", {"name": "Leo", "role": "listener", "password": "leo-pass-1"}, cookie=admin)
leo = j("POST", "/api/login", {"name": "Leo", "password": "leo-pass-1"})[2].get("set-cookie").split(";")[0]
st, r, _ = j("POST", f"/api/rips/{DRIVE}/eject", cookie=leo)
check("with accounts: a listener may not eject or rip (it says why)", st == 403 and r.get("need") == "import", (st, r))
check("…nor change the ripping settings", j("PUT", "/api/settings/ripping", {"off": []}, cookie=leo)[0] == 403)

print(json.dumps({"ok": ok, "fail": fail}))
