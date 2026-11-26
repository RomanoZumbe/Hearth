"""Listening plan phase 1b: physical media on live inputs. The built-in media and your own; an
input's default and the media it may have; choosing one when the input plays and changing it
while it plays (the zone shows it); a play per session and medium while nothing recognises the
tracks (counted, with the medium), not in "Recently heard"; filtering plays by medium; deleting
an own medium. This server's input with a tone; the Last.fm rule shortened by 10."""
import json, os, time, urllib.error, urllib.request

B = os.environ.get("HEARTH_URL", "http://127.0.0.1:9350")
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


def wait(cond, timeout=10):
    end = time.time() + timeout
    while time.time() < end:
        try:
            v = cond()
            if v:
                return v
        except Exception:
            pass
        time.sleep(0.2)
    return None


m = get("/api/media")
check("nine built-in media, with icons; no input set up yet", [x["id"] for x in m["media"]] == ["vinyl", "reel", "cassette", "cd", "minidisc", "dat", "8track", "shellac", "tuner"]
      and m["media"][0] == {"id": "vinyl", "name": "Vinyl", "icon": "album", "own": False} and m["inputs"] == {} and "reel" in m["icons"], m)
code, own = call("POST", "/api/media", {"name": "Lathe cut", "icon": "album"})
check("one of your own added", code == 200 and own == {"id": "own-lathe-cut", "name": "Lathe cut", "icon": "album", "own": True}, (code, own))
for why, body in [("the same name again", {"name": "lathe CUT", "icon": "album"}), ("a built-in name", {"name": "Vinyl", "icon": "album"}), ("an unknown icon", {"name": "X", "icon": "rocket"}), ("no name", {"name": " ", "icon": "album"})]:
    code, _ = call("POST", "/api/media", body)
    check(f"refused: {why}", code == 400, code)

# the input's media
code, _ = call("PUT", "/api/inputs/local/media", {"default": "cd", "allowed": ["vinyl", "cassette"]})
check("refused: a default that isn't one of the input's media", code == 400, code)
code, _ = call("PUT", "/api/inputs/local/media", {"default": "vinyl", "allowed": ["vinyl", "nonsense"]})
check("refused: an unknown medium", code == 400, code)
code, m = call("PUT", "/api/inputs/local/media", {"default": "vinyl", "allowed": ["vinyl", "cassette", "own-lathe-cut"]})
check("the input: vinyl by default; vinyl, cassette or a lathe cut", code == 200 and m["inputs"]["local"] == {"default": "vinyl", "allowed": ["vinyl", "cassette", "own-lathe-cut"]}, m)

# playing it
zone = get("/api/zones")[0]
zid = zone["id"]
call("POST", f"/api/zones/{zid}/input", {"id": "local"})
med = lambda: (get(f"/api/zones/{zid}") or {}).get("medium")
check("played without a choice: its default, vinyl, shows on the zone", wait(lambda: (med() or {}).get("id") == "vinyl"), med())
s = wait(lambda: next((p for p in get("/api/plays?kind=input") if p.get("source") == "session"), None))
check("a play for the session: kind input, titled by the medium, the input as album", s and s["title"] == "Vinyl" and s["album"] and s["medium"] == "vinyl" and s["input_id"] == "local" and s.get("ended") is None, s)
time.sleep(3.5)
code, r = call("PUT", "/api/inputs/local/medium", {"medium": "cassette"})
check("changed while playing: cassette", code == 200 and r["medium"]["id"] == "cassette" and wait(lambda: (med() or {}).get("id") == "cassette"), (code, r, med()))
pl = wait(lambda: (x := [p for p in get("/api/plays?kind=input") if p.get("source") == "session"]) and len(x) == 2 and x)
check("…the vinyl session ends (counted: over 3 s) and a cassette one starts", pl and pl[0]["medium"] == "cassette" and pl[0].get("ended") is None and pl[1]["medium"] == "vinyl" and pl[1].get("ended") and pl[1]["counted"], pl)
code, _ = call("PUT", "/api/inputs/local/medium", {"medium": "cd"})
check("refused: a medium the input doesn't have", code == 400, code)

call("POST", f"/api/zones/{zid}/input", {"id": "local", "medium": "own-lathe-cut"})
check("chosen when playing: your own lathe cut", wait(lambda: (med() or {}).get("name") == "Lathe cut"), med())
check("plays filtered by medium", wait(lambda: (x := get("/api/plays?medium=cassette")) and all(p["medium"] == "cassette" for p in x) and len(x) == 1))
check("sessions aren't in 'Recently heard' (that's for recognised tracks)", get("/api/history?input=local") == [])

# deleting an own medium
code, _ = call("DELETE", "/api/media/own-lathe-cut")
m = get("/api/media")
check("your own medium deleted: the input forgets it, back to its default", code == 204 and m["inputs"]["local"]["allowed"] == ["vinyl", "cassette"] and wait(lambda: (med() or {}).get("id") == "vinyl"), (code, m["inputs"], med()))
code, _ = call("DELETE", "/api/media/vinyl")
check("a built-in one can't be deleted", code == 404, code)
call("POST", f"/api/zones/{zid}/control", {"action": "stop"})
check("stopped: the session closes", wait(lambda: all(p.get("ended") for p in get("/api/plays?kind=input"))))

print(json.dumps({"failures": fail, "ok": ok}, separators=(",", ":")))
