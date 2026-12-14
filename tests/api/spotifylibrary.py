"""Spotify library plan, phase 1: the account's saved albums, followed artists and playlists,
mirrored for the library pages. The fake Web API serves them two to a page (offset paging for
albums and playlists, cursor paging for artists). Checks: nothing before the login, a sync
right after it (all pages, Spotify's order, when each album was saved), Sync now, an album
unsaved in Spotify going away on the next sync, the old manual links untouched, nothing
written to Spotify, and the mirror emptied when the account disconnects.
argv: fake Web API log."""
import json, os, sys, time, urllib.error, urllib.parse, urllib.request
import http.client

B = os.environ.get("HEARTH_URL", "http://127.0.0.1:9350")
APILOG = sys.argv[1]
FAKE = "http://127.0.0.1:18600"
ok = fail = 0


def check(name, cond, info=""):
    global ok, fail
    ok, fail = (ok + 1, fail) if cond else (ok, fail + 1)
    print("PASS" if cond else "FAIL", name, "" if cond else info, flush=True)


def call(method, path, body=None, base=B):
    r = urllib.request.Request(base + path, method=method, data=json.dumps(body).encode() if body is not None else None, headers={"content-type": "application/json"})
    try:
        with urllib.request.urlopen(r, timeout=15) as res:
            t = res.read()
            return res.status, json.loads(t) if t else None
    except urllib.error.HTTPError as e:
        t = e.read()
        try:
            return e.code, json.loads(t) if t else None
        except ValueError:
            return e.code, None


def raw_get(url):
    u = urllib.parse.urlsplit(url)
    c = http.client.HTTPConnection(u.hostname, u.port, timeout=15)
    c.request("GET", u.path + (f"?{u.query}" if u.query else ""))
    r = c.getresponse()
    return r.status, r.getheader("location"), r.read()


def login():
    _, loc, _ = raw_get(f"{B}/api/spotify/login?origin={urllib.parse.quote(B)}")
    _, back, _ = raw_get(loc)
    raw_get(back)


def wait(cond, timeout=15):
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


def saved():
    return call("GET", "/api/spotify/saved")[1]


def writes():
    try:
        return [c for c in json.load(open(APILOG)) if c.get("method") in ("PUT", "POST", "DELETE") and "/spotify/v1/" in c.get("path", "")]
    except (FileNotFoundError, ValueError):
        return []


# ---- before the login: empty
s0 = saved()
check("before the login the Spotify library is empty", s0 and s0["albums"] == [] and s0["artists"] == [] and s0["playlists"] == [], s0)
check("…and Sync now says Spotify isn't connected", call("POST", "/api/spotify/sync")[0] == 409)

call("PUT", "/api/spotify", {"client_id": "testclient"})
login()
call("POST", "/api/library/linked/albums", {"service": "spotify", "id": "abc"})  # linked by hand, as before
s = wait(lambda: (lambda x: x if x["state"].get("synced_at") and not x["state"]["syncing"] else None)(saved()))
check("the login reads the library at once", s, saved() and saved()["state"])
if s:
    check("saved albums: all pages, in Spotify's order", [a["title"] for a in s["albums"]] == ["Origin of Symmetry", "OK Computer", "Live in Spotify"], [a["title"] for a in s["albums"]])
    a = s["albums"][0]
    check("…as albums with service, artist, year, cover and track count", a["service"] == "spotify" and a["id"] == "abc" and a["artist"] == "Muse" and a["year"] == 2001 and a["cover"] and a["track_count"] == 2, a)
    check("…and when each was saved", s["albums"][2]["added_at"] > s["albums"][0]["added_at"] > s["albums"][1]["added_at"] > 0, [x["added_at"] for x in s["albums"]])
    check("followed artists: all pages (cursor)", [x["name"] for x in s["artists"]] == ["Muse", "Radiohead", "Test Band"] and s["artists"][1]["image"] == "https://i.example/rh", s["artists"])
    check("playlists: all pages, their size from either field", [(p["name"], p["tracks"]) for p in s["playlists"]] == [("Road Trip", 2), ("Chill", 40), ("Morning", 7)], s["playlists"])
    check("the state counts them", (s["state"]["albums"], s["state"]["artists"], s["state"]["playlists"]) == (3, 3, 3) and not s["state"]["error"], s["state"])

# ---- an album unsaved in Spotify goes on the next sync; links by hand stay
call("POST", "/spotify/control", {"library": {"albums": 1}}, base=FAKE)
before = s["state"]["synced_at"] if s else 0
check("Sync now", call("POST", "/api/spotify/sync")[0] == 202)
s2 = wait(lambda: (lambda x: x if (x["state"].get("synced_at") or 0) > before and not x["state"]["syncing"] else None)(saved()))
check("…an album no longer saved in Spotify is gone", s2 and [a["title"] for a in s2["albums"]] == ["Origin of Symmetry"], s2 and [a["title"] for a in s2["albums"]])
linked = call("GET", "/api/library/linked")[1]
check("…the album linked by hand stays linked", any(a["id"] == "abc" for a in linked["albums"]), linked)
check("nothing is written to Spotify", writes() == [], writes())

# ---- the account disconnected: the mirror empties
call("DELETE", "/api/spotify/account")
s3 = wait(lambda: (lambda x: x if x["albums"] == [] and x["artists"] == [] and x["playlists"] == [] else None)(saved()))
check("disconnecting the account empties the Spotify library", s3, saved())
call("POST", "/spotify/control", {"library": {"albums": 3}}, base=FAKE)

print(json.dumps({"ok": ok, "fail": fail}))
