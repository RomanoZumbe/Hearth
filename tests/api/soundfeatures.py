"""Sound features (automatic playlists plan, phase 1): the background analysis stores tempo,
key, energy, danceability and moods; track details show them; search finds them (bpm:, energy:,
dance:, key:, camelot:, mood:); tracks analysed by an older analysis version are analysed again
in the background, keeping their loudness until then. Library: tests/gen/sound.py (click tracks
at 120 and 174 BPM, chords in A minor and C major, silence).
argv: the server's database file."""
import json, os, sqlite3, sys, time, urllib.error, urllib.parse, urllib.request

B = os.environ.get("HEARTH_URL", "http://127.0.0.1:9350")
DB = sys.argv[1]
ok = fail = 0


def check(name, cond, info=""):
    global ok, fail
    ok, fail = (ok + 1, fail) if cond else (ok, fail + 1)
    print("PASS" if cond else "FAIL", name, "" if cond else info, flush=True)


def api(path):
    try:
        with urllib.request.urlopen(B + path, timeout=15) as r:
            return r.status, json.loads(r.read() or b"null")
    except urllib.error.HTTPError as e:
        return e.code, e.read().decode(errors="replace")


def wait(fn, t=120):
    end = time.time() + t
    while time.time() < end:
        v = fn()
        if v:
            return v
        time.sleep(0.5)
    return fn()


def done():
    a = api("/api/status")[1]["analysis"]
    return a["total"] > 0 and a["analysed"] >= a["total"] and a


check("all tracks get analysed (version 3)", wait(done, 180), api("/api/status")[1].get("analysis"))
album = next(a for a in api("/api/albums")[1] if a["title"] == "Known Features")
tracks = {t["title"]: t for t in api(f"/api/albums/{album['id']}")[1]["tracks"]}
by = lambda word: next(t for title, t in tracks.items() if word in title)
details = lambda t: api(f"/api/tracks/{t['id']}/details")[1]["analysis"]

# moods are worked out for the whole library after each batch of tracks, a moment after the
# last track counts as analysed: wait for them
wait(lambda: details(by("174"))["moods"] or details(by("Minor"))["moods"], 30)
c120, c174, am, cmaj, sil = (details(by(w)) for w in ("120", "174", "Minor", "Major", "Silence"))
check("tempo: the 120 BPM click track", c120["bpm"] is not None and abs(c120["bpm"] - 120) <= 2, c120)
check("…and the 174 BPM one (not halved)", c174["bpm"] is not None and abs(c174["bpm"] - 174) <= 2, c174)
check("key: A minor chords → A minor (8A)", (am["key"], am["camelot"]) == ("A minor", "8A"), am)
check("…C major chords → C major (8B)", (cmaj["key"], cmaj["camelot"]) == ("C major", "8B"), cmaj)
check("energy: clicks above sustained chords", c120["energy"] > am["energy"], (c120["energy"], am["energy"]))
check("danceability: the beat dances, the chords don't", c120["danceability"] > am["danceability"] + 0.2, (c120["danceability"], am["danceability"]))
check("silence: no features, but still analysed", sil["bpm"] is None and sil["key"] is None and sil["energy"] is None, sil)
check("moods are filled in from the library's own range", isinstance(c174["moods"], list) and (c174["moods"] or am["moods"]), (c174["moods"], am["moods"]))
check("…the slow chords in a minor key are melancholic", "melancholic" in am["moods"], am["moods"])


def q(text):
    code, r = api("/api/query?q=" + urllib.parse.quote(text))
    if isinstance(r, dict) and "error" in r:
        return 400, r["error"]  # errors come back inline, with a position
    return code, ({t["title"] for t in r.get("tracks", [])} if isinstance(r, dict) else r)


code, r = q("bpm:115..125")
check("search bpm:115..125 → the 120 click track only", code == 200 and any("120" in t for t in r) and not any("174" in t for t in r), (code, r))
code, r = q("bpm:174")
check("…bpm:174 (within 3 BPM)", code == 200 and any("174" in t for t in r) and len(r) == 1, (code, r))
code, r = q('key:"A minor"')
check('key:"A minor"', code == 200 and r == {by("Minor")["title"]}, (code, r))
code, r = q("key:Am")
check("…key:Am (short form) is the same", code == 200 and r == {by("Minor")["title"]}, (code, r))
code, r = q("camelot:8B")
check("camelot:8B → C major", code == 200 and r == {by("Major")["title"]}, (code, r))
code, r = q("energy:>50%")
check("energy:>50% → the click tracks", code == 200 and r and all("Clicks" in t for t in r), (code, r))
code, r = q("dance:>0.4 -bpm:170..180")
check("dance:>0.4 combined with NOT", code == 200 and r == {by("120")["title"]}, (code, r))
code, r = q("mood:melancholic")
check("mood:melancholic finds the minor chords", code == 200 and by("Minor")["title"] in r, (code, r))
code, r = q("key:H-moll")
check("an unknown key is a helpful error", code == 400 and "key" in str(r), (code, r))
code, r = q("mood:grumpy")
check("…so is an unknown mood", code == 400 and "calm" in str(r), (code, r))

# ---- re-analysis of an older analysis version, resumable (per track)
loud_before = c120.get("lufs")
db = sqlite3.connect(DB, timeout=10)
db.execute("UPDATE track_analysis SET version = 2, bpm = NULL, energy = NULL, key_name = NULL, camelot = NULL, moods = NULL")
db.commit()
db.close()
mid = details(by("120"))
check("an old analysis keeps its loudness until it's redone", mid["lufs"] == loud_before and mid["bpm"] is None, mid)
st = api("/api/status")[1]["analysis"]
check("…and counts as not analysed yet", st["analysed"] < st["total"], st)
check("tracks of an older version are analysed again in the background", wait(done, 120), api("/api/status")[1]["analysis"])
again = details(by("120"))
check("…with their features back", again["bpm"] is not None and abs(again["bpm"] - 120) <= 2 and again["lufs"] == loud_before, again)

print(json.dumps({"ok": ok, "fail": fail}))
