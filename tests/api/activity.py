"""Multi-user phase 8: avatars and the activity feed (a silent virtual output).

- Avatars: your own picture (PNG/JPEG/WebP/GIF, at most 512 KB; others refused), shown to
  everyone let in, in /api/people with a version; admins set others' pictures, others can't;
  removing it.
- The feed: playing, adding, removing, moving, clearing, skipping, stopping, party requests,
  approvals, taking back and skipping requests, playlist changes; each with who, the zone or
  playlist and what. Admins see everything, others the zones, their own and playlists they
  can see; filters by zone and person; paging.
"""
import base64, json, os, time, urllib.error, urllib.request

B = os.environ.get("HEARTH_URL", "http://127.0.0.1:9350")
ok = fail = 0
PNG = base64.b64decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==")


def check(name, cond, info=""):
    global ok, fail
    if cond:
        ok += 1
        print("PASS", name)
    else:
        fail += 1
        print("FAIL", name, info)


def req(path, method="GET", body=None, cookie=None, raw=None, ctype="application/json"):
    h = {"content-type": ctype}
    if cookie:
        h["cookie"] = cookie
    data = raw if raw is not None else (json.dumps(body).encode() if body is not None else None)
    r = urllib.request.Request(B + path, data=data, method=method, headers=h)
    try:
        res = urllib.request.urlopen(r, timeout=15)
        t = res.read()
        if res.headers.get("content-type", "").startswith("image/"):
            return res.status, t, res.headers
        return res.status, (json.loads(t) if t else None), res.headers
    except urllib.error.HTTPError as e:
        t = e.read()
        try:
            return e.code, json.loads(t), e.headers
        except Exception:
            return e.code, None, e.headers


def wait(fn, t=8):
    end = time.time() + t
    while time.time() < end:
        v = fn()
        if v:
            return v
        time.sleep(0.15)
    return fn()


_, _, h = req("/api/setup", "POST", {"name": "Admin", "password": "admin-pass-1"})
admin = h.get("set-cookie").split(";")[0]
ids = {}
for name, role in [("Uma", "user"), ("Leo", "listener")]:
    ids[name] = req("/api/users", "POST", {"name": name, "role": role, "password": f"{name.lower()}-pass-1"}, cookie=admin)[1]["id"]
login = lambda n: req("/api/login", "POST", {"name": n, "password": f"{n.lower()}-pass-1"})[2].get("set-cookie").split(";")[0]
uma, leo = login("Uma"), login("Leo")

# ---- avatars
code, body, _ = req("/api/me/avatar", "PUT", raw=PNG, cookie=leo, ctype="image/png")
check("your own picture", code == 200 and body["avatar"] > 0, body)
v = body["avatar"]
code, img, hd = req(f"/api/users/{ids['Leo']}/avatar", cookie=uma)
check("…everyone let in sees it, as it was", code == 200 and img == PNG and hd.get("content-type") == "image/png")
people = req("/api/people", cookie=uma)[1]
check("/api/people: names, colours and the picture's version (no roles)", any(p["id"] == ids["Leo"] and p["avatar"] == v and p["color"] and "role" not in p for p in people), people)
code, body, _ = req("/api/me/avatar", "PUT", raw=b"not a picture at all", cookie=leo, ctype="image/png")
check("not a picture: refused", code == 400 and "picture" in body["error"], body)
code, body, _ = req("/api/me/avatar", "PUT", raw=PNG + b"\0" * (600 * 1024), cookie=leo, ctype="image/png")
check("too large: refused", code == 400 and "512 KB" in body["error"], body)
check("someone else's picture: not for users", req(f"/api/users/{ids['Leo']}/avatar", "PUT", raw=PNG, cookie=uma, ctype="image/png")[0] == 403)
check("…admins may", req(f"/api/users/{ids['Uma']}/avatar", "PUT", raw=PNG, cookie=admin, ctype="image/png")[0] == 200)
check("removing your own", req("/api/me/avatar", "DELETE", cookie=leo)[0] == 204 and req(f"/api/users/{ids['Leo']}/avatar", cookie=uma)[0] == 404
      and next(p for p in req("/api/people", cookie=uma)[1] if p["id"] == ids["Leo"])["avatar"] is None)
check("a guest sees the people list too", req("/api/people")[0] == 200)

# ---- the feed: the queue
zid = next(o["zone_id"] for o in req("/api/outputs", cookie=admin)[1] if o["kind"] == "null")
z = lambda: req(f"/api/zones/{zid}", cookie=admin)[1]
albums = req("/api/albums", cookie=admin)[1]
long = next(a for a in albums if a["title"] == "Long Tones")
other = next(a for a in albums if a["title"] != "Long Tones")
tracks = req(f"/api/albums/{other['id']}", cookie=admin)[1]["tracks"]
feed = lambda c=admin, q="": req(f"/api/activity{q}", cookie=c)[1]["entries"]
latest = lambda c=admin: (feed(c) or [{}])[0]

nlong = len(req(f"/api/albums/{long['id']}", cookie=admin)[1]["tracks"])
req(f"/api/zones/{zid}/queue", "POST", {"album_id": long["id"], "mode": "replace"}, cookie=admin)
e = latest()
check("playing an album: who, what, where", e.get("kind") == "play" and e["who"] == "Admin" and e["text"] == f"played {nlong} tracks of Long Tones" and e["zone_id"] == zid and e["zone"] and e["user_id"] is not None, e)
wait(lambda: z()["state"] == "playing")
req(f"/api/zones/{zid}/queue", "POST", {"track_ids": [tracks[0]["id"]], "mode": "append"}, cookie=leo)
e = latest()
check("a listener adds a track", e["kind"] == "add" and e["who"] == "Leo" and e["text"] == f"added \"{tracks[0]['title']}\" by {tracks[0]['artist']}", e)
req(f"/api/zones/{zid}/queue", "POST", {"track_ids": [tracks[1]["id"]], "mode": "next"}, cookie=uma)
check("…to play next", latest()["text"].endswith("to play next"), latest())
np = z()["now_playing"]
req(f"/api/zones/{zid}/control", "POST", {"action": "next"}, cookie=uma)
check("skipping names the track", latest()["kind"] == "skip" and latest()["text"] == f"skipped \"{np['title']}\" by {np['artist']}", latest())
leos = next(q for q in z()["queue"] if q.get("added_by") == ids["Leo"])
req(f"/api/zones/{zid}/queue/move_item", "POST", {"uid": leos["uid"], "after": None}, cookie=leo)
check("moving an item", latest()["kind"] == "move" and tracks[0]["title"] in latest()["text"], latest())
req(f"/api/zones/{zid}/queue/item/{leos['uid']}", "DELETE", cookie=leo)
check("removing it", latest()["kind"] == "remove" and latest()["who"] == "Leo", latest())
req(f"/api/zones/{zid}/control", "POST", {"action": "pause"}, cookie=leo)
check("pausing isn't news", latest()["kind"] == "remove")
req(f"/api/zones/{zid}/control", "POST", {"action": "stop"}, cookie=admin)
check("stopping", latest()["kind"] == "stop" and latest()["text"] == "stopped playing", latest())
wait(lambda: z()["state"] == "stopped")
req(f"/api/zones/{zid}/queue", "DELETE", cookie=uma)
check("clearing", latest()["kind"] == "clear" and latest()["who"] == "Uma", latest())

# ---- party requests
req(f"/api/zones/{zid}/queue", "POST", {"album_id": long["id"], "mode": "replace"}, cookie=admin)
wait(lambda: z()["state"] == "playing")
req(f"/api/zones/{zid}/party", "PUT", {"on": True}, cookie=admin)
req(f"/api/zones/{zid}/queue", "POST", {"track_ids": [tracks[0]["id"]], "mode": "append"}, cookie=leo)
check("a request", latest()["kind"] == "request" and latest()["text"].startswith("asked for"), latest())
rid = z()["party"]["pending"][0]["id"]
req(f"/api/zones/{zid}/party/requests/{rid}/approve", "POST", cookie=admin)
check("approving names whose request it was", latest()["kind"] == "approve" and latest()["text"].startswith("approved Leo's request for"), latest())
req(f"/api/zones/{zid}/queue", "POST", {"track_ids": [tracks[1]["id"]], "mode": "append"}, cookie=leo)
rid = z()["party"]["pending"][0]["id"]
req(f"/api/zones/{zid}/party/requests/{rid}", "DELETE", cookie=leo)
check("taking a request back", latest()["kind"] == "request_back" and latest()["text"].startswith("took back their request"), latest())
req(f"/api/zones/{zid}/queue", "POST", {"track_ids": [tracks[1]["id"]], "mode": "append"}, cookie=leo)
rid = z()["party"]["pending"][0]["id"]
req(f"/api/zones/{zid}/party/requests/{rid}", "DELETE", cookie=admin)
check("an approver skipping one", latest()["kind"] == "request_skip" and latest()["text"].startswith("skipped Leo's request"), latest())
req(f"/api/zones/{zid}/party", "PUT", {"on": False}, cookie=admin)
req(f"/api/zones/{zid}/control", "POST", {"action": "stop"}, cookie=admin)

# ---- playlists: who sees what
pid = req("/api/playlists", "POST", {"name": "Uma's secret", "visibility": "private", "track_ids": [tracks[0]["id"]]}, cookie=uma)[1]["id"]
req(f"/api/playlists/{pid}/tracks", "POST", {"track_ids": [tracks[1]["id"]]}, cookie=uma)
kinds = lambda c: [(e["kind"], e.get("playlist_id")) for e in feed(c)]
check("a private playlist: its owner sees making and adding", ("playlist_create", pid) in kinds(uma) and ("playlist_add", pid) in kinds(uma))
check("…others don't", not any(p == pid for _, p in kinds(leo)))
check("…admins see everything", ("playlist_add", pid) in kinds(admin))
sid = req("/api/playlists", "POST", {"name": "Together", "visibility": "collaborative"}, cookie=uma)[1]["id"]
req(f"/api/playlists/{sid}/tracks", "POST", {"album_id": other["id"]}, cookie=leo)
e = latest(uma)
check("a collaborative playlist: everyone sees who added what", e["kind"] == "playlist_add" and e["who"] == "Leo" and e["text"] == f"added {len(tracks)} tracks of {other['title']} to the playlist \"Together\"" and ("playlist_add", sid) in kinds(leo), e)
entry = req(f"/api/playlists/{sid}", cookie=uma)[1]["tracks"][0]
req(f"/api/playlists/{sid}/entries/{entry['entry']}", "DELETE", cookie=uma)
check("removing from a playlist names the track", latest(uma)["kind"] == "playlist_remove" and entry["title"] in latest(uma)["text"], latest(uma))
req(f"/api/playlists/{sid}", "PATCH", {"name": "All of us"}, cookie=uma)
check("renaming", latest(uma)["text"] == "renamed the playlist \"Together\" to \"All of us\"", latest(uma))
req(f"/api/playlists/{pid}", "DELETE", cookie=uma)
check("deleting: for the owner and admins", latest(uma)["kind"] == "playlist_delete" and latest(admin)["kind"] == "playlist_delete" and latest(leo)["kind"] != "playlist_delete")
check("guests see the zones' activity", any(e["kind"] == "approve" for e in feed(None)) and not any(e["kind"].startswith("playlist_create") and e["playlist_id"] == pid for e in feed(None)))

# ---- filters and paging
check("by zone", feed(admin, f"?zone={zid}") and all(e["zone_id"] == zid for e in feed(admin, f"?zone={zid}")))
check("by person", feed(admin, f"?user={ids['Leo']}") and all(e["user_id"] == ids["Leo"] for e in feed(admin, f"?user={ids['Leo']}")))
first = feed(admin, "?limit=3")
older = feed(admin, f"?limit=3&before={first[-1]['id']}")
check("paging: three at a time, older ones after", len(first) == 3 and len(older) == 3 and older[0]["id"] < first[-1]["id"])

print(json.dumps({"ok": ok, "fail": fail}))
