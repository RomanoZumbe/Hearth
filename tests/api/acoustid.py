"""Recognition plan phase 4: AcoustID on a live input (this server's own input, fed a fake
"record": three 6 s tones with 1.5 s of silence between them). A fake fpcalc and fake AcoustID,
MusicBrainz and Cover Art Archive servers; time limits shortened. Settings (key never sent back,
fpcalc found); "Listening…" during the first track; looked up when it ends, with its real
length, into the history; the release followed: the next track shown at once and confirmed 1.5 s
in; a wrong expectation taken back and looked up at its end instead; switching it off.
argv: fake-source log, fake fpcalc log."""
import json, os, sys, time, urllib.error, urllib.request

B = os.environ.get("HEARTH_URL", "http://127.0.0.1:9350")
LOG, FPLOG = sys.argv[1], sys.argv[2]
ok = fail = 0


def check(name, cond, info=""):
    global ok, fail
    ok, fail = (ok + 1, fail) if cond else (ok, fail + 1)
    print("PASS" if cond else "FAIL", name, "" if cond else info, flush=True)


def call(method, path, body=None):
    r = urllib.request.Request(B + path, method=method, data=json.dumps(body).encode() if body is not None else None, headers={"content-type": "application/json"})
    try:
        with urllib.request.urlopen(r, timeout=15) as res:
            t = res.read()
            return res.status, json.loads(t) if t else None
    except urllib.error.HTTPError as e:
        return e.code, None


def get(path):
    return call("GET", path)[1]


def wait(cond, timeout=15):
    end = time.time() + timeout
    while time.time() < end:
        try:
            v = cond()
            if v:
                return v
        except Exception:
            pass
        time.sleep(0.1)
    return None


def lookups():
    return [l["form"] for l in map(json.loads, open(LOG)) if l.get("path") == "/acoustid/v2/lookup"]


st = get("/api/recognition")
check("settings: no key, fpcalc found, silence −50 dBFS for 1 s, nothing switched off", st == {"key": False, "fpcalc": True, "silence_db": -50.0, "silence_ms": 1000, "off": []}, st)
code, _ = call("PUT", "/api/recognition", {"key": "not a key!"})
check("a malformed key is refused", code == 400, code)
code, _ = call("PUT", "/api/recognition", {"silence_db": -10})
check("a silence threshold out of range is refused", code == 400, code)
code, st = call("PUT", "/api/recognition", {"key": "test-key"})
check("the key saved, never sent back", code == 200 and st["key"] is True and "test-key" not in json.dumps(st), st)

# play the "record" (the input starts with the first track)
zone = get("/api/zones")[0]
zid = zone["id"]
call("POST", f"/api/zones/{zid}/input", {"id": "local"})
t0 = time.time()
rec = lambda: (get(f"/api/zones/{zid}") or {}).get("recognized")
r = wait(lambda: (x := rec()) and x.get("listening") and x, 5)
check("during the first track: Listening…", r and r["listening"] and r["source"] == "acoustid" and r["title"] == "", r)

# the first track ends: looked up with its real length, into the history
hist = lambda: get("/api/history?input=local") or []
# (the entry is written in three steps, start, cover, end: wait for the end, which a loaded
# machine can take a moment longer to show)
h = wait(lambda: (x := hist()) and x[0]["title"] == "Song One" and x[0].get("ended") and x, 14)
e = h[0] if h else {}
check("after it ends it's looked up: Song One by Tone Band, from Tones LP, with its MusicBrainz id", e.get("artist") == "Tone Band" and e.get("album") == "Tones LP" and e.get("mbid") == "rec-1" and e.get("source") == "acoustid", e)
check("…with its real start and end (about 6 s) and its cover", e.get("ended") and 4500 <= e["ended"] - e["started"] <= 7500 and e.get("art_url"), e)
lk = lookups()
check("…the lookup sent the key, the fingerprint and the real length (about 6 s), nothing else", lk and lk[0]["client"] == "test-key" and lk[0]["fingerprint"] == "fp-440" and lk[0]["duration"] in ("5", "6", "7")
      and set(lk[0]) == {"client", "format", "meta", "duration", "fingerprint"}, lk)
fp = [json.loads(l) for l in open(FPLOG) if l.strip()]
check("…fpcalc got the raw audio of that track", fp and fp[0]["freq"] == 440 and "-format" in fp[0]["args"] and "s16le" in fp[0]["args"], fp[:1])

# the release is followed: the next track shows at once
r = wait(lambda: (x := rec()) and x.get("title") == "Song Two" and x.get("art_url") and x, 6)
check("the next track shows as soon as it starts: Song Two, from the release", r and r["album"] == "Tones LP" and r["source"] == "acoustid" and r["duration_ms"] == 6000 and not r.get("listening") and r.get("art_url"), r)
check("…and it's checked once it has played a while (a lookup with the expected length)", wait(lambda: any(l["fingerprint"] == "fp-660" and l["duration"] == "6" for l in lookups()), 5), lookups())
time.sleep(0.5)
check("…confirmed: still shown", (rec() or {}).get("title") == "Song Two")
check("…and in the history", wait(lambda: any(x["title"] == "Song Two" for x in hist()), 3))

# the third track isn't what the release says: taken back, looked up at its end
r = wait(lambda: (x := rec()) and x.get("title") == "Song Three" and x, 8)
check("the third track is expected: Song Three", r, rec())
check("…the check says otherwise: taken back, Listening… again", wait(lambda: (x := rec()) and x.get("listening"), 5), rec())
check("…and not in the history", not any(x["title"] == "Song Three" for x in hist()))
h = wait(lambda: (x := hist()) and x[0]["title"] == "Other Song" and x, 10)
check("…at its end it's looked up with its real length: Other Song by Someone Else", h and h[0]["artist"] == "Someone Else" and h[0]["mbid"] == "rec-9", h and h[0])

# switched off for this input
code, st = call("PUT", "/api/inputs/local/recognition", {"on": False})
check("switched off for the input", code == 200 and st["off"] == ["local"], st)
n = len(lookups())
time.sleep(4)
check("…nothing shown, no more lookups", rec() is None and len(lookups()) == n, (rec(), len(lookups()) - n))
call("POST", f"/api/zones/{zid}/control", {"action": "stop"})
code, st = call("PUT", "/api/recognition", {"key": None})
check("the key removed", st["key"] is False)

print(json.dumps({"failures": fail, "ok": ok}, separators=(",", ":")))
