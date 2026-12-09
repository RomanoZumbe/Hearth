"""Offline plan phase 1: what the phone needs to play on its own. A track's original file
(content type, ETag, range requests, 304 on a matching ETag); resolving albums, playlists and
tracks into what the phone keeps; plays from the phone (also hours old) into the history with
the phone's name. Then with accounts: a person's token gets files, a guest and a device don't,
another person's private playlist stays out, the plays are the person's."""
import json, os, time, urllib.error, urllib.request

B = os.environ.get("HEARTH_URL", "http://127.0.0.1:9350")
ok = fail = 0


def check(name, cond, info=""):
    global ok, fail
    ok, fail = (ok + 1, fail) if cond else (ok, fail + 1)
    print("PASS" if cond else "FAIL", name, "" if cond else info, flush=True)


def req(method, path, body=None, headers=None, raw=False):
    h = {"content-type": "application/json", **(headers or {})}
    r = urllib.request.Request(B + path, method=method, data=json.dumps(body).encode() if body is not None else None, headers=h)
    try:
        with urllib.request.urlopen(r, timeout=15) as res:
            t = res.read()
            if raw:
                return res.status, t, {k.lower(): v for k, v in res.headers.items()}
            return res.status, json.loads(t) if t else None
    except urllib.error.HTTPError as e:
        if raw:
            return e.code, e.read(), {k.lower(): v for k, v in e.headers.items()}
        return e.code, None


def get(path, **kw):
    return req("GET", path, **kw)[1]


albums = get("/api/albums")
album = albums[0]
tracks = get(f"/api/albums/{album['id']}")["tracks"]
t0 = tracks[0]

# ---- the file
st, data, h = req("GET", f"/api/tracks/{t0['id']}/file", raw=True)
check("a track's file: 200, its content type, an ETag", st == 200 and h.get("content-type", "").startswith("audio/") and h.get("etag", "").startswith('"'), (st, h))
check("…the whole file (an audio file: ID3/MP3 or fLaC)", data[:3] in (b"ID3", b"fLa") and int(h.get("content-length", 0)) == len(data), data[:8])
st, part, h2 = req("GET", f"/api/tracks/{t0['id']}/file", headers={"Range": "bytes=4-1003"}, raw=True)
check("…a range: 206 with just those bytes", st == 206 and part == data[4:1004] and h2.get("content-range", "").startswith("bytes 4-1003/"), (st, len(part), h2.get("content-range")))
st, _, _ = req("GET", f"/api/tracks/{t0['id']}/file", headers={"If-None-Match": h["etag"]}, raw=True)
check("…the same ETag again: 304 (or the file once more)", st in (304, 200), st)
st, _ = req("GET", "/api/tracks/999999/file")
check("…an unknown track: 404", st == 404, st)

# ---- resolving
pl = req("POST", "/api/playlists", {"name": "Offline list", "track_ids": [t["id"] for t in tracks[:2]], "visibility": "shared"})[1]
st, r = req("POST", "/api/offline/resolve", {"albums": [album["id"]], "playlists": [pl["id"]], "tracks": [t0["id"], 999999]})
a = (r or {}).get("albums", [{}])[0]
check("resolve: the album with all its tracks", st == 200 and a.get("id") == album["id"] and a.get("title") == album["title"] and len(a.get("tracks", [])) == len(tracks), (st, r))
x = next((t for t in a["tracks"] if t["id"] == t0["id"]), {})
check("…each track with what the phone keeps", all(k in x for k in ("id", "title", "artist", "album", "album_id", "duration_ms", "size", "version", "mime", "file", "art")) and x["file"] == f"/api/tracks/{x['id']}/file" and x["size"] == len(data), x)
check("…the playlist with its tracks", [t["id"] for t in r["playlists"][0]["tracks"]] == [t["id"] for t in tracks[:2]] and r["playlists"][0]["name"] == "Offline list", r["playlists"])
check("…single tracks, unknown ones left out", [t["id"] for t in r["tracks"]] == [t0["id"]], r["tracks"])

# ---- plays from the phone
started = int(time.time() * 1000) - 3 * 3600 * 1000
st, r = req("POST", "/api/me/plays", {"device": "Pixel 8", "plays": [{"track_id": t0["id"], "started": started, "played_ms": t0["duration_ms"]}, {"track_id": tracks[1]["id"], "started": started + t0["duration_ms"], "played_ms": 1000}, {"track_id": 999999, "started": started, "played_ms": 5}]})
check("phone plays: recorded (unknown tracks left out)", st == 200 and r == {"recorded": 2}, (st, r))
plays = get("/api/plays?limit=10")
mine = [p for p in plays if p.get("source") == "phone"]
full = next((p for p in mine if p["track_id"] == t0["id"]), {})
check("…in the history with the phone's name and their time, counted", full.get("zone_name") == "Pixel 8" and full.get("started") == started and full.get("counted") and full.get("ended") == started + t0["duration_ms"], full)
short = next((p for p in mine if p["track_id"] == tracks[1]["id"]), {})
check("…a short one as skipped", short.get("skipped") and not short.get("counted"), short)

# ---- with accounts
st, _, h = req("POST", "/api/setup", {"name": "Ada", "password": "ada-pass-1"}, raw=True)
cookie = (h.get("set-cookie") or "").split(";")[0]
check("the first admin", st == 200 and cookie, st)
C = {"cookie": cookie}
st, _ = req("GET", f"/api/tracks/{t0['id']}/file")
check("without logging in: no file", st in (401, 403), st)
st, r = req("POST", "/api/me/tokens", {"label": "Hearth app on Pixel 8"}, headers=C)
T = {"Authorization": f"Bearer {r['token']}"}
st, data2, _ = req("GET", f"/api/tracks/{t0['id']}/file", headers=T, raw=True)
check("the app's token for the person: the file", st == 200 and data2 == data, st)
st, r = req("POST", "/api/me/device", {"label": "Pixel 8 speaker"}, headers=C)
D = {"Authorization": f"Bearer {r['token']}"}
st, _ = req("GET", f"/api/tracks/{t0['id']}/file", headers=D)
check("a device token: no file", st == 403, st)
st, _ = req("POST", "/api/offline/resolve", {"albums": [album["id"]]}, headers=D)
check("…and nothing resolved", st == 403, st)
req("POST", "/api/users", {"name": "Uma", "role": "user", "password": "uma-pass-1"}, headers=C)
st, _, h = req("POST", "/api/login", {"name": "Uma", "password": "uma-pass-1"}, raw=True)
U = {"cookie": (h.get("set-cookie") or "").split(";")[0]}
private = req("POST", "/api/playlists", {"name": "Ada private", "track_ids": [t0["id"]], "visibility": "private"}, headers=C)[1]
st, r = req("POST", "/api/offline/resolve", {"playlists": [private["id"], pl["id"]]}, headers=U)
check("another person's private playlist stays out", st == 200 and [p["id"] for p in r["playlists"]] == [pl["id"]], r)
st, r = req("POST", "/api/me/plays", {"device": "Pixel 8", "plays": [{"track_id": t0["id"], "started": started + 10, "played_ms": t0["duration_ms"]}]}, headers=T)
p = next((p for p in get("/api/plays?limit=20", headers=C) if p.get("started") == started + 10), {})
check("plays with the token are the person's", st == 200 and p.get("user_name") == "Ada", p)

print(json.dumps({"failures": fail, "ok": ok}, separators=(",", ":")))
raise SystemExit(1 if fail else 0)
