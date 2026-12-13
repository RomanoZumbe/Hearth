"""Ripping and recording plan, phase 2: recording live inputs.

The server's system audio is a test input playing generated WAVs (ffmpeg in real time, never to
a speaker); a fake `busctl` plays a desktop media player whose position runs; fake AcoustID and
fpcalc know three tones. Checked:
1. silences cut and AcoustID names: the cut points (exact to the 100 ms level windows, here
   exact), one draft per album (two albums), album, artist, MusicBrainz ids, the cover; the
   recording stops by itself after the silence limit and says so; the input was kept open with
   no zone playing it, and is closed afterwards; the files pass `flac -t`;
2. the player's reports: names, cuts on a silence where there is one (exact) and else at the
   reported change (within 0.4 s), the cut-off last track marked incomplete and not kept;
3. the maximum length; recording twice is refused; settings are checked; who may record.
argv: the WAV the input plays, the fake player's file, the staging folder."""
import json, os, struct, subprocess, sys, time, urllib.error, urllib.request, wave, math

B = os.environ.get("HEARTH_URL", "http://127.0.0.1:9350")
SRC, MPRIS, STAGING = sys.argv[1], sys.argv[2], sys.argv[3]
RATE = 48000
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


def get(path, cookie=None):
    return j("GET", path, cookie=cookie)[1]


def wav(parts):
    """parts: (Hz or 0, seconds)"""
    with wave.open(SRC + ".tmp.wav", "wb") as w:
        w.setnchannels(2)
        w.setsampwidth(2)
        w.setframerate(RATE)
        frames = bytearray()
        n0 = 0
        for f, secs in parts:
            n = int(round(secs * RATE))
            for i in range(n):
                v = int(math.sin(2 * math.pi * f * (n0 + i) / RATE) * 9000) if f else 0
                frames += struct.pack("<hh", v, v)
            n0 += n
        w.writeframes(bytes(frames))
    os.replace(SRC + ".tmp.wav", SRC)


def player(**p):
    with open(MPRIS + ".tmp", "w") as f:
        json.dump({"players": [dict({"name": "org.mpris.MediaPlayer2.fake", "identity": "Fake Player", "status": "Playing"}, **p)] if p else []}, f)
    os.replace(MPRIS + ".tmp", MPRIS)


def wait(cond, timeout=40):
    end = time.time() + timeout
    while time.time() < end:
        v = cond()
        if v:
            return v
        time.sleep(0.25)
    return None


def drafts():
    return {d["id"]: get(f"/api/drafts/{d['id']}") for d in get("/api/drafts")["drafts"]}


def flac_ok(path):
    return subprocess.run(["flac", "-t", "-s", path], capture_output=True).returncode == 0


inp = next(i for i in get("/api/inputs") if i["kind"] == "system")
IID = inp["id"]
j("PUT", "/api/recognition", {"key": "test-key", "silence_ms": 800})
check("recording settings: checked", j("PUT", "/api/settings/recording", {"silence_stop_s": 0, "max_s": 60})[0] == 400)
check("…saved", j("PUT", "/api/settings/recording", {"silence_stop_s": 4, "max_s": 3600})[0] == 200 and get("/api/settings/recording") == {"silence_stop_s": 4, "max_s": 3600})

# ---- 1. silences and AcoustID
player()
wav([(0, 0.5), (440, 3), (0, 1.5), (660, 3), (0, 1.5), (880, 3), (0, 40)])
before = set(drafts())
st, r, _ = j("POST", f"/api/inputs/{IID}/record")
did = r["draft_id"] if st == 200 else None
check("record: a draft for it", st == 200 and did, r)
time.sleep(1.5)
i = next(x for x in get("/api/inputs") if x["id"] == IID)
check("…the input is open with no zone playing it, and shows the recording", i["active"] and i["recording"] and i["recording"]["draft_id"] == did and i["recording"]["elapsed_ms"] > 500, i)
d = get(f"/api/drafts/{did}")
check("…the draft is in Review, recording", d["state"] == "recording" and d["kind"] == "recording" and d["recording"] and inp["name"] in d["source"], d)
check("…tracks so far, as they start", wait(lambda: (get(f"/api/drafts/{did}")["recording"] or {}).get("tracks", 0) >= 2, 12), get(f"/api/drafts/{did}").get("recording"))
check("recording twice is refused", j("POST", f"/api/inputs/{IID}/record")[0] == 400)
check("it stops by itself after 4 s of silence", wait(lambda: not get("/api/recordings") and get(f"/api/drafts/{did}")["state"] == "ready", 40), get(f"/api/drafts/{did}"))
check("…and the input closes", wait(lambda: not next(x for x in get("/api/inputs") if x["id"] == IID)["active"], 5))
ds = drafts()
new = {k: v for k, v in ds.items() if k not in before}
tones = next((v for v in new.values() if v["album"] == "Tones LP"), None)
other = next((v for v in new.values() if v["album"] == "Elsewhere"), None)
check("two albums: two drafts", len(new) == 2 and tones and other, [(v["album"], len(v["tracks"])) for v in new.values()])
if tones and other:
    tt, ot = tones["tracks"], other["tracks"]
    check("…Tones LP: Song One and Song Two by Tone Band, MusicBrainz ids, the release's cover", [t["title"] for t in tt] == ["Song One", "Song Two"] and tones["album_artist"] == "Tone Band"
          and tones["mb_release"] == "rel-tones" and [t.get("mb_recording") for t in tt] == ["rec-1", "rec-2"] and tones["cover"], tones)
    check("…its year and genres from MusicBrainz (the release AcoustID found)", tones["year"] == 2020 and tones["genre"] == "Ambient; Drone", (tones["year"], tones["genre"]))
    check("…Elsewhere: Other Song by Someone Else", [t["title"] for t in ot] == ["Other Song"] and ot[0]["artist"] == "Someone Else", other)
    check("…cut at the silences: 4.5 s, 4.5 s and 3 s (the trailing silence left out)", [t["duration_ms"] for t in tt] == [4500, 4500] and [t["duration_ms"] for t in ot] == [3000], ([t["duration_ms"] for t in tt], [t["duration_ms"] for t in ot]))
    check("…where in the session each lies", [(t["start_sample"], t["end_sample"]) for t in tt] == [(0, 216000), (216000, 432000)] and (ot[0]["start_sample"], ot[0]["end_sample"]) == (0, 144000), [(t.get("start_sample"), t.get("end_sample")) for t in tt + ot])
    check("…complete tracks, all kept", all(t["keep"] and not t["incomplete"] for t in tt + ot))
    check("…the draft says why it stopped", tones["extra"].get("stopped") == "4 s of silence" and tones["extra"].get("session") == "session.flac", tones["extra"])
    check("…and where it was recorded (for the library: the input, its device, system audio)", tones["extra"].get("input") == IID and tones["extra"].get("input_name") == inp["name"]
          and tones["extra"].get("device") == inp["device"] and tones["extra"].get("input_kind") == "system", tones["extra"])
    files = [os.path.join(STAGING, str(tones["id"]), "session.flac")] + [os.path.join(STAGING, str(tones["id"]), t["file"]) for t in tt] + [os.path.join(STAGING, str(other["id"]), t["file"]) for t in ot]
    check("…the files pass flac -t (the album's session too)", all(flac_ok(f) for f in files), files)
    check("…16-bit like the input, at its rate", all(t["bits"] == 16 and t["rate"] == RATE for t in tt))

# ---- 2. the player's reports
wav([(440, 4), (0, 1), (660, 4), (880, 40)])
before = set(drafts())
art = "http://127.0.0.1:18610/img/fake-player-art.png"
st, r, _ = j("POST", f"/api/inputs/{IID}/record")
did = r["draft_id"]
# the audio's start, as the server counts it (the input starts before the answer comes back)
rec = wait(lambda: next((x for x in get("/api/recordings") if x["elapsed_ms"] >= 300), None), 5)
t0 = time.time() - rec["elapsed_ms"] / 1000
player(title="Song A", artist=["Band"], album="Album P", length_us=4_000_000, started_at=t0, art=art)
time.sleep(max(0, t0 + 5 - time.time()))
player(title="Song B", artist=["Band"], album="Album P", length_us=4_000_000, started_at=t0 + 5, art=art)
time.sleep(max(0, t0 + 9 - time.time()))
player(title="Song C", artist=["Band"], album="Album P", length_us=200_000_000, started_at=t0 + 9, art=art)
time.sleep(max(0, t0 + 12.5 - time.time()))
check("…tracks so far follow the player", (get(f"/api/drafts/{did}")["recording"] or {}).get("tracks") == 3, get(f"/api/drafts/{did}").get("recording"))
st, _, _ = j("DELETE", f"/api/inputs/{IID}/record")
check("stop: cut and named in the background", st == 200 and wait(lambda: get(f"/api/drafts/{did}")["state"] == "ready", 20), get(f"/api/drafts/{did}"))
player()
d = get(f"/api/drafts/{did}")
tr = d["tracks"]
check("the player's names: Song A, B, C of Album P by Band, one draft, its cover", [t["title"] for t in tr] == ["Song A", "Song B", "Song C"] and d["album"] == "Album P" and d["album_artist"] == "Band" and d["cover"] and set(drafts()) - before == {did}, d)
if len(tr) == 3:
    check("…year and genre found from the player's artist and album", d["year"] == 2011 and d["genre"] == "Shoegaze", (d["year"], d["genre"]))
    check("…A from the start, B cut on the silence (exact)", tr[0]["start_sample"] == 0 and tr[1]["start_sample"] == 5 * RATE, [(t["start_sample"], t["end_sample"]) for t in tr])
    check("…C where the player said it began, no silence there (within 0.4 s)", abs(tr[2]["start_sample"] - 9 * RATE) <= 0.4 * RATE, tr[2]["start_sample"] / RATE)
    check("…C was cut off by the stop: incomplete, not kept; A and B kept", tr[2]["incomplete"] and not tr[2]["keep"] and tr[0]["keep"] and tr[1]["keep"] and not tr[0]["incomplete"], [(t["incomplete"], t["keep"]) for t in tr])
    check("…stopped by hand: no reason given", d["extra"].get("stopped") is None and d["extra"].get("cut_by") == "names", d["extra"])

# ---- 3. the maximum length; who may
j("PUT", "/api/settings/recording", {"silence_stop_s": 600, "max_s": 2})
wav([(440, 30)])
st, r, _ = j("POST", f"/api/inputs/{IID}/record")
did = r["draft_id"]
check("the maximum length stops it, and says so", wait(lambda: get(f"/api/drafts/{did}")["state"] == "ready", 20) and get(f"/api/drafts/{did}")["extra"].get("stopped") == "it reached the maximum length (2 s)", get(f"/api/drafts/{did}"))
d = get(f"/api/drafts/{did}")
check("…loud from the start to the end: one part, incomplete, recognised", len(d["tracks"]) == 1 and d["tracks"][0]["incomplete"] and d["tracks"][0]["title"] == "Song One" and abs(d["tracks"][0]["duration_ms"] - 2000) <= 100, d["tracks"])
check("stopping when nothing records: 400", j("DELETE", f"/api/inputs/{IID}/record")[0] == 400)
check("an input that isn't there: 404", j("POST", "/api/inputs/nope/record")[0] in (400, 404))

# ---- 4. a disk too full to cut: the session stays whole, nothing half-made is left, Cut again
j("PUT", "/api/settings/recording", {"silence_stop_s": 4, "max_s": 3600})
wav([(0, 0.5), (440, 3), (0, 1.5), (660, 3), (0, 1.5), (880, 3), (0, 40)])
before = set(drafts())
full = STAGING + ".full"
open(full, "w").close()
st, r, _ = j("POST", f"/api/inputs/{IID}/record")
did = r["draft_id"]
d = wait(lambda: (lambda d: d if d["state"] == "problem" else None)(get(f"/api/drafts/{did}")), 40)
check("a full disk while cutting: the draft needs a look and says why", d and "not enough free space" in (d.get("problem") or ""), d)
check("…no tracks, the session kept for editing, no draft left from the other album", d and not d["tracks"] and d["extra"].get("session") == "session.flac"
      and os.path.exists(os.path.join(STAGING, str(did), "session.flac")) and set(drafts()) - before == {did}, (d, sorted(set(drafts()) - before)))
check("…Cut again while the disk is still full: it fails again and says so, nothing left over",
      j("POST", f"/api/drafts/{did}/recut")[0] == 200 and wait(lambda: get(f"/api/drafts/{did}")["state"] == "problem", 20) and set(drafts()) - before == {did})
os.remove(full)
st, r, _ = j("POST", f"/api/drafts/{did}/recut")
check("Cut again: cutting in the background", st == 200 and r["state"] in ("cutting", "ready"), (st, r))
check("…cut like the first time: two albums, named by AcoustID, from the kept plan", wait(lambda: get(f"/api/drafts/{did}")["state"] == "ready", 30)
      and sorted(v["album"] for k, v in drafts().items() if k not in before) == ["Elsewhere", "Tones LP"], [(v["album"], v["state"], len(v["tracks"])) for k, v in drafts().items() if k not in before])
check("…the stop reason kept", get(f"/api/drafts/{did}")["extra"].get("stopped") in ("4 s of silence", None) and any(v["extra"].get("stopped") == "4 s of silence" for k, v in drafts().items() if k not in before))
check("Cut again on a draft that is fine: refused", j("POST", f"/api/drafts/{did}/recut")[0] == 400)

_, _, h = j("POST", "/api/setup", {"name": "Admin", "password": "admin-pass-1"})
admin = h.get("set-cookie").split(";")[0]
for n, role in [("Uma", "user"), ("Leo", "listener")]:
    j("POST", "/api/users", {"name": n, "role": role, "password": f"{n.lower()}-pass-1"}, cookie=admin)
login = lambda n: j("POST", "/api/login", {"name": n, "password": f"{n.lower()}-pass-1"})[2].get("set-cookie").split(";")[0]
uma, leo = login("Uma"), login("Leo")
st, r, _ = j("POST", f"/api/inputs/{IID}/record", cookie=leo)
check("with accounts: a listener may not record (it says why)", st == 403 and r.get("need") == "record", (st, r))
check("…users may by default", "record" in get("/api/me", cookie=uma)["can"])
j("PUT", "/api/settings/recording", {"silence_stop_s": 600, "max_s": 2}, cookie=admin)
st, r, _ = j("POST", f"/api/inputs/{IID}/record", cookie=uma)
check("…Uma records: the draft is hers", st == 200 and wait(lambda: get(f"/api/drafts/{r['draft_id']}", cookie=admin)["state"] == "ready", 20)
      and get(f"/api/drafts/{r['draft_id']}", cookie=admin)["owner"] == next(u["id"] for u in get("/api/users", cookie=admin) if u["name"] == "Uma"), r)

print(json.dumps({"ok": ok, "fail": fail}))
