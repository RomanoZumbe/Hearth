"""The server's own system audio shows what its desktop's media player plays (MPRIS), like a
bridge PC's: title, artist, album, length, position, cover (also a local file), paused, a new
track; cleared when the capture stops. A fake busctl and a fake player (HEARTH_FAKE_MPRIS); the
capture is a generated tone (HEARTH_CAPTURE_CMD) played on a silent virtual output."""
import json, os, struct, time, urllib.request, zlib

B = os.environ.get("HEARTH_URL", "http://127.0.0.1:9350")
MPRIS = os.environ["HEARTH_FAKE_MPRIS"]
ok = fail = 0


def check(name, cond, info=""):
    global ok, fail
    if cond:
        ok += 1
        print("PASS", name)
    else:
        fail += 1
        print("FAIL", name, info)


def call(method, path, body=None, raw=False):
    r = urllib.request.Request(B + path, data=json.dumps(body).encode() if body is not None else None, method=method, headers={"content-type": "application/json"})
    t = urllib.request.urlopen(r, timeout=10).read()
    return t if raw else (json.loads(t) if t else None)


def wait(fn, t=12):
    end = time.time() + t
    while time.time() < end:
        try:
            v = fn()
            if v:
                return v
        except Exception:
            pass
        time.sleep(0.25)
    return None


def png(seed, size=8):
    rgb = bytes([hash(seed) & 255, 90, 160])
    chunk = lambda t, d: struct.pack(">I", len(d)) + t + d + struct.pack(">I", zlib.crc32(t + d) & 0xFFFFFFFF)
    raw = b"".join(b"\x00" + rgb * size for _ in range(size))
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", size, size, 8, 2, 0, 0, 0)) + chunk(b"IDAT", zlib.compress(raw)) + chunk(b"IEND", b"")


def players(*ps):
    with open(MPRIS + ".tmp", "w") as f:
        json.dump({"players": list(ps)}, f)
    os.replace(MPRIS + ".tmp", MPRIS)


cover = png("local", 10)
path = os.path.join(os.path.dirname(MPRIS), f"local cover {os.getpid()}.png")
open(path, "wb").write(cover)
song = {"name": "org.mpris.MediaPlayer2.spotify", "identity": "Spotify", "status": "Playing", "title": "Desk Song", "artist": ["Desk Band"],
        "album": "Desk Album", "length_us": 180_000_000, "position_us": 5_000_000, "art": "file://" + urllib.request.pathname2url(path)}
players(song)

local = next((i for i in call("GET", "/api/inputs") if i["id"] == "local"), None)
check("the server's own system audio is an input", local and local["kind"] == "system", call("GET", "/api/inputs"))
zone = next(z for z in call("GET", "/api/zones") if any(o["kind"] == "null" for o in z["outputs"]))
zid = zone["id"]
call("POST", f"/api/zones/{zid}/input", {"id": "local"})
rec = lambda: (call("GET", f"/api/zones/{zid}") or {}).get("recognized")
r = wait(lambda: (x := rec()) and x.get("art_url") and x)
check("a zone playing it shows the desktop player's track", r and r["title"] == "Desk Song" and r["artist"] == "Desk Band" and r["album"] == "Desk Album", r)
check("…with length, position, playing, source and player", r and r["duration_ms"] == 180_000 and r["playing"] and r["source"] == "mpris" and r["player"] == "Spotify", r)
check("…and the player's local cover", r and call("GET", r["art_url"], raw=True) == cover, r)
check("the inputs list knows it too", (next(i for i in call("GET", "/api/inputs") if i["id"] == "local").get("recognized") or {}).get("title") == "Desk Song")
players({**song, "title": "Next Song", "position_us": 0, "art": ""})
r = wait(lambda: (x := rec()) and x["title"] == "Next Song" and x)
check("the next track shows within a few seconds", r is not None, rec())
players({**song, "title": "Next Song", "status": "Paused", "art": ""})
check("paused: shown as paused", wait(lambda: (x := rec()) and x["playing"] is False))
call("POST", f"/api/zones/{zid}/control", {"action": "stop"})
check("the zone stops, the capture ends: the track info goes", wait(lambda: not (next(i for i in call("GET", "/api/inputs") if i["id"] == "local").get("recognized")), 10))

print(json.dumps({"ok": ok, "fail": fail}))
