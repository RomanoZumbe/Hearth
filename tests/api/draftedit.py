"""Ripping and recording plan, phase 3: editing a recording's parts.

A recording-like draft (one session file of tones with silences between, the tracks cut from it)
comes from the test-only route. Checked: the waveform (whole and zoomed, silences where they
are); moving cut points, splitting, merging, deleting parts, with names kept by track id and
only changed parts cut again; each cut file holds exactly its part of the session (sample for
sample, by ffmpeg); refusals; trimming silence (proposed, not saved); the session's audio with
byte ranges; previewing in a zone (a virtual output), which isn't listening history.
argv: the staging folder."""
import hashlib, json, os, subprocess, sys, time, urllib.error, urllib.request

B = os.environ.get("HEARTH_URL", "http://127.0.0.1:9350")
STAGING = sys.argv[1]
R = 44100
ok = fail = 0


def check(name, cond, info=""):
    global ok, fail
    ok, fail = (ok + 1, fail) if cond else (ok, fail + 1)
    print("PASS" if cond else "FAIL", name, "" if cond else info, flush=True)


def call(method, path, body=None, headers=None):
    hd = dict(headers or {})
    data = None
    if body is not None:
        data, hd["content-type"] = json.dumps(body).encode(), "application/json"
    r = urllib.request.Request(B + path, method=method, data=data, headers=hd)
    try:
        with urllib.request.urlopen(r, timeout=60) as res:
            return res.status, res.read(), res.headers
    except urllib.error.HTTPError as e:
        return e.code, e.read(), e.headers


def j(method, path, body=None):
    st, raw, _ = call(method, path, body)
    try:
        return st, json.loads(raw) if raw else None
    except ValueError:
        return st, raw


def pcm(path):
    return subprocess.run(["ffmpeg", "-v", "error", "-i", path, "-f", "s16le", "-"], capture_output=True).stdout


st, d = j("POST", "/api/drafts/test", {"session": True, "tail": 1, "album": "Edits", "album_artist": "Cut Band",
                                       "tracks": [{"title": "One", "gap": 0.5, "seconds": 2, "freq": 440}, {"title": "Two", "gap": 1, "seconds": 2, "freq": 660}, {"title": "Three", "gap": 1, "seconds": 2, "freq": 880}]})
did = d["id"]
total = int(9.5 * R)
dir_ = os.path.join(STAGING, str(did))
session = pcm(os.path.join(dir_, "session.flac"))
check("a recording-like draft: three tracks cut from a 9.5 s session", st == 200 and len(d["tracks"]) == 3 and len(session) == total * 4 and [(t["start_sample"], t["end_sample"]) for t in d["tracks"]] == [(int(0.5 * R), int(2.5 * R)), (int(3.5 * R), int(5.5 * R)), (int(6.5 * R), int(8.5 * R))], d)

# ---- waveform
st, wf = j("GET", f"/api/drafts/{did}/waveform?n=95")
loud = [max(abs(a), abs(b)) > 10 for a, b in wf["peaks"]]
check("the waveform: 95 steps of 0.1 s, silent where the gaps are", st == 200 and wf["samples"] == total and wf["rate"] == R and len(wf["peaks"]) == 95
      and not any(loud[0:5]) and all(loud[5:25]) and not any(loud[25:35]) and all(loud[35:55]) and not any(loud[86:95]), "".join("#" if x else "." for x in loud))
check("…it was kept for next time (levels.bin)", os.path.exists(os.path.join(dir_, "levels.bin")))
st, z = j("GET", f"/api/drafts/{did}/waveform?from={int(2 * R)}&to={int(3 * R)}&n=10")
zl = [max(abs(a), abs(b)) > 10 for a, b in z["peaks"]]
check("…zoomed: 2–3 s, the track ending at 2.5 s", zl == [True] * 5 + [False] * 5 and z["from"] == 2 * R, zl)

# ---- moving cut points (parts that include the silences)
ids = [t["id"] for t in d["tracks"]]
files0 = {t["id"]: t["file"] for t in d["tracks"]}
parts = [{"id": ids[0], "start": 0, "end": int(3.5 * R)}, {"id": ids[1], "start": int(3.5 * R), "end": int(6.5 * R)}, {"id": ids[2], "start": int(6.5 * R), "end": int(8.5 * R)}]
st, e = j("PUT", f"/api/drafts/{did}/parts", {"parts": parts})
check("moving cut points: the parts take in the silences, names stay", st == 200 and [t["duration_ms"] for t in e["tracks"]] == [3500, 3000, 2000] and [t["title"] for t in e["tracks"]] == ["One", "Two", "Three"], e)
check("…only changed parts are cut again (Three keeps its file)", e["tracks"][2]["file"] == files0[ids[2]] and e["tracks"][0]["file"] != files0[ids[0]], [t["file"] for t in e["tracks"]])
check("…the old files are gone", sorted(f for f in os.listdir(dir_) if f.endswith(".flac") and f != "session.flac") == sorted(t["file"] for t in e["tracks"]), os.listdir(dir_))
exact = all(pcm(os.path.join(dir_, t["file"])) == session[t["start_sample"] * 4:t["end_sample"] * 4] for t in e["tracks"])
check("…each file holds exactly its part of the session, sample for sample", exact)

# ---- split, merge, delete
p = [{"id": ids[0], "start": 0, "end": int(3.5 * R)}, {"id": ids[1], "start": int(3.5 * R), "end": int(5 * R)}, {"start": int(5 * R), "end": int(6.5 * R), "title": "Two (end)"}, {"id": ids[2], "start": int(6.5 * R), "end": int(8.5 * R)}]
st, e = j("PUT", f"/api/drafts/{did}/parts", {"parts": p})
check("split: four tracks, numbered in order, the new one named", st == 200 and [t["title"] for t in e["tracks"]] == ["One", "Two", "Two (end)", "Three"] and [t["number"] for t in e["tracks"]] == [1, 2, 3, 4] and e["tracks"][2]["keep"], e["tracks"])
new_id = e["tracks"][2]["id"]
p = [{"id": ids[0], "start": 0, "end": int(3.5 * R)}, {"id": ids[1], "start": int(3.5 * R), "end": int(6.5 * R)}, {"id": ids[2], "start": int(6.5 * R), "end": int(8.5 * R)}]
st, e = j("PUT", f"/api/drafts/{did}/parts", {"parts": p})
check("merge (a cut removed): back to three, the merged one keeps the first one's name", st == 200 and [t["title"] for t in e["tracks"]] == ["One", "Two", "Three"] and new_id not in [t["id"] for t in e["tracks"]], e["tracks"])
st, e = j("PUT", f"/api/drafts/{did}/parts", {"parts": [p[0], p[2]]})
check("delete a part: Two is gone, its file too", st == 200 and [t["title"] for t in e["tracks"]] == ["One", "Three"] and len([f for f in os.listdir(dir_) if f.endswith(".flac") and f != "session.flac"]) == 2, e["tracks"])
check("…the draft's length follows", e["duration_ms"] == 5500, e["duration_ms"])

# ---- refusals
bad = [
    ("overlapping parts", [{"id": ids[0], "start": 0, "end": int(4 * R)}, {"id": ids[2], "start": int(3 * R), "end": int(8 * R)}]),
    ("past the end", [{"id": ids[0], "start": 0, "end": total + 1}]),
    ("shorter than half a second", [{"id": ids[0], "start": 0, "end": int(0.2 * R)}]),
    ("nothing", []),
    ("a track named twice", [{"id": ids[0], "start": 0, "end": R}, {"id": ids[0], "start": 2 * R, "end": 3 * R}]),
]
for name, parts in bad:
    check(f"refused: {name}", j("PUT", f"/api/drafts/{did}/parts", {"parts": parts})[0] == 400)
check("refused: another draft's track", j("PUT", f"/api/drafts/{did}/parts", {"parts": [{"id": 999999, "start": 0, "end": R}]})[0] in (400, 404))
check("…and nothing changed", [t["title"] for t in j("GET", f"/api/drafts/{did}")[1]["tracks"]] == ["One", "Three"])

# ---- trimming silence
st, tr = j("GET", f"/api/drafts/{did}/trim?pad_ms=200")
tp = {x["id"]: x for x in tr["parts"]}
check("trim silence: One loses its leading second-ish (0.3 s .. 2.7 s with 0.2 s kept)", st == 200 and abs(tp[ids[0]]["start"] - int(0.3 * R)) <= R // 100 + 1 and abs(tp[ids[0]]["end"] - int(2.7 * R)) <= R // 100 + 1, tp)
check("…Three had no silence: unchanged", (tp[ids[2]]["start"], tp[ids[2]]["end"]) == (int(6.5 * R), int(8.5 * R)), tp[ids[2]])
check("…only proposed, not saved", j("GET", f"/api/drafts/{did}")[1]["tracks"][0]["start_sample"] == 0)

# ---- session audio, zone preview
st, raw, h = call("GET", f"/api/drafts/{did}/session/audio", headers={"range": "bytes=0-3"})
check("the session's audio with byte ranges (listen from any point)", st == 206 and raw == b"fLaC" and h["content-type"] == "audio/flac")
zone = next(z for z in j("GET", "/api/zones")[1] if z["name"] == "Virtual Output 1")
plays0 = len(j("GET", "/api/plays?limit=100")[1])
st, _ = j("POST", f"/api/drafts/{did}/play", {"zone": zone["id"], "track": ids[2], "position_ms": 500})
time.sleep(1.5)
zs = j("GET", f"/api/zones/{zone['id']}")[1]
check("preview in a zone: its tracks, from Three", st == 202 and zs["state"] == "playing" and [q["title"] for q in zs["queue"]] == ["One", "Three"] and zs["index"] == 1 and zs["queue"][1]["album"] == "Edits", zs)
time.sleep(1.5)
j("POST", f"/api/zones/{zone['id']}/control", {"action": "stop"})
time.sleep(0.5)
check("…not listening history", len(j("GET", "/api/plays?limit=100")[1]) == plays0)

# ---- a draft without a recording
st2, d2 = j("POST", "/api/drafts/test", {"tracks": [{"seconds": 1}]})
check("a draft that isn't a recording has no waveform to edit", j("GET", f"/api/drafts/{d2['id']}/waveform")[0] == 400 and j("PUT", f"/api/drafts/{d2['id']}/parts", {"parts": [{"start": 0, "end": R}]})[0] == 400)

print(json.dumps({"ok": ok, "fail": fail}))
