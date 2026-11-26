"""Reordering the queue (drag and drop) and uploading artist pictures.

- Queue moves: the order changes, whatever plays keeps playing at its new position (also when
  it is the item moved), its play in the history isn't split, out-of-range moves are refused.
- Artist pictures: upload (PNG/JPEG/WebP), served with an ETag (304 when unchanged, a new one
  when replaced), wrong types and too big pictures refused, removal, upload again after removal.
"""
import json, os, struct, time, urllib.error, urllib.request, zlib

B = os.environ.get("HEARTH_URL", "http://127.0.0.1:9350")
ok = fail = 0


def check(name, cond, info=""):
    global ok, fail
    if cond:
        ok += 1
        print("PASS", name)
    else:
        fail += 1
        print("FAIL", name, info)


def req(path, method="GET", body=None, raw=None, headers=None):
    h = dict(headers or {})
    data = None
    if body is not None:
        data = json.dumps(body).encode()
        h["content-type"] = "application/json"
    elif raw is not None:
        data = raw
    r = urllib.request.Request(B + path, data=data, method=method, headers=h)
    try:
        res = urllib.request.urlopen(r, timeout=15)
        return res.status, res.read(), res.headers
    except urllib.error.HTTPError as e:
        return e.code, e.read(), e.headers


def api(path, body=None, method=None):
    code, t, _ = req(path, method or ("POST" if body is not None else "GET"), body)
    return json.loads(t) if t else None


def wait(fn, t=8):
    end = time.time() + t
    while time.time() < end:
        v = fn()
        if v:
            return v
        time.sleep(0.2)
    return fn()


def png(w, h, rgb):
    raw = b"".join(b"\x00" + bytes(rgb) * w for _ in range(h))
    chunk = lambda t, d: struct.pack(">I", len(d)) + t + d + struct.pack(">I", zlib.crc32(t + d) & 0xffffffff)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0)) + chunk(b"IDAT", zlib.compress(raw)) + chunk(b"IEND", b"")


# ---- queue moves (a silent virtual output)
zid = next(o["zone_id"] for o in api("/api/outputs") if o["kind"] == "null")
# the long album first: its 90 s tracks outlast the test
albums = sorted(api("/api/albums"), key=lambda a: a["title"] != "Long Tones")
api(f"/api/zones/{zid}/queue", {"album_id": albums[0]["id"], "mode": "replace"})
for a in albums[1:]:
    api(f"/api/zones/{zid}/queue", {"album_id": a["id"], "mode": "append"})
z = wait(lambda: (lambda z: z if z["state"] == "playing" and z["position_ms"] > 300 and len(z["queue"]) >= 5 else None)(api(f"/api/zones/{zid}")))
# by track id (titles repeat between albums)
ids = lambda z: [q["track_id"] for q in z["queue"]]
titles = ids(z)
check("an album plays", z and z["index"] == 0, z and z["state"])
code, _, _ = req(f"/api/zones/{zid}/queue/move", "POST", {"from": 3, "to": 1})
z = wait(lambda: (lambda z: z if ids(z)[1] == titles[3] else None)(api(f"/api/zones/{zid}")))
want = [titles[0], titles[3], titles[1], titles[2]] + titles[4:]
check("moving an item later in the queue up", code == 204 and z and ids(z) == want, z and ids(z))
check("…the playing track plays on", z["index"] == 0 and z["state"] == "playing" and z["now_playing"]["track_id"] == titles[0])
before = api(f"/api/zones/{zid}")["position_ms"]
req(f"/api/zones/{zid}/queue/move", "POST", {"from": 0, "to": 2})
z = wait(lambda: (lambda z: z if z["index"] == 2 else None)(api(f"/api/zones/{zid}")))
check("moving the playing track: it plays on at its new place", z and z["now_playing"]["track_id"] == titles[0] and z["state"] == "playing" and z["position_ms"] >= before,
      z and (z["index"], z["now_playing"]["title"], z["position_ms"], before))
check("…the queue around it", ids(z) == [titles[3], titles[1], titles[0], titles[2]] + titles[4:], ids(z))
time.sleep(2.5)
z = api(f"/api/zones/{zid}")
check("…and keeps playing (no restart, nothing skipped)", z["index"] == 2 and z["now_playing"]["track_id"] == titles[0] and z["position_ms"] > before, (z["index"], z["position_ms"]))
plays = [p for p in api("/api/plays?limit=20") if p.get("track_id") == titles[0]]
check("…its play in the history isn't split", len(plays) == 1 and not plays[0].get("ended"), [(p["title"], p.get("ended")) for p in api("/api/plays?limit=20")])
check("a move out of range is refused", req(f"/api/zones/{zid}/queue/move", "POST", {"from": 0, "to": 99})[0] == 400)
check("an unknown zone", req("/api/zones/nope/queue/move", "POST", {"from": 0, "to": 1})[0] == 404)
api(f"/api/zones/{zid}/control", {"action": "pause"})
req(f"/api/zones/{zid}/queue/move", "POST", {"from": 2, "to": 0})
z = wait(lambda: (lambda z: z if z["index"] == 0 else None)(api(f"/api/zones/{zid}")))
check("paused: the paused track's place follows it too", z and z["now_playing"]["track_id"] == titles[0] and z["state"] == "paused", z and (z["index"], z["state"]))
api(f"/api/zones/{zid}/control", {"action": "stop"})

# ---- artist pictures
artist = api("/api/artists")[0]
aid = artist["id"]
red = png(4, 4, (220, 40, 40))
code, _, _ = req(f"/api/artists/{aid}/image", "PUT", raw=red, headers={"content-type": "image/png"})
code2, data, h = req(f"/api/artists/{aid}/image")
etag = h.get("etag")
check("uploading an artist picture", code == 204 and code2 == 200 and data == red and h.get("content-type") == "image/png", (code, code2))
check("…served for the browser to check back (ETag, no-cache)", etag and "no-cache" in h.get("cache-control", ""), dict(h))
check("…unchanged: 304", req(f"/api/artists/{aid}/image", headers={"if-none-match": etag})[0] == 304)
blue = png(6, 6, (40, 40, 220))
time.sleep(1.1)
req(f"/api/artists/{aid}/image", "PUT", raw=blue, headers={"content-type": "image/png"})
code, data, h = req(f"/api/artists/{aid}/image", headers={"if-none-match": etag})
check("replaced: the old ETag gets the new picture", code == 200 and data == blue and h.get("etag") != etag)
code, t, _ = req(f"/api/artists/{aid}/image", "PUT", raw=b"GIF89a....", headers={"content-type": "image/gif"})
check("not a JPEG, PNG or WebP: refused", code == 400 and b"JPEG, PNG or WebP" in t, t)
code, t, _ = req(f"/api/artists/{aid}/image", "PUT", raw=b"\x89PNG\r\n\x1a\n" + b"\0" * (4 << 20), headers={"content-type": "image/png"})
check("too big: refused", code == 400 and b"larger than 4 MB" in t, (code, t[:80]))
check("an unknown artist", req("/api/artists/999999/image", "PUT", raw=red, headers={"content-type": "image/png"})[0] == 404)
check("removing it", req(f"/api/artists/{aid}/image", "DELETE")[0] == 204 and req(f"/api/artists/{aid}/image")[0] == 404)
req(f"/api/artists/{aid}/image", "PUT", raw=red, headers={"content-type": "image/png"})
check("uploading again after removing", req(f"/api/artists/{aid}/image")[1] == red)

# ---- an artist without albums of their own (only on a compilation)
guest = next(a for a in api("/api/artists") if a["name"] == "Other Artist")
check("…has no albums of their own", api(f"/api/albums?artist_id={guest['id']}") == [])
g = api(f"/api/artists/{guest['id']}")
check("the artist: name and their songs on others' albums", g["name"] == "Other Artist" and len(g["tracks"]) >= 1 and all(t["album"] == "Hi-Res Sampler" for t in g["tracks"]), g)
check("an unknown artist", req("/api/artists/999999")[0] == 404)

print(json.dumps({"ok": ok, "fail": fail}))
