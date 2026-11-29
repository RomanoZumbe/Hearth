"""Multi-user phase 3: collaborative queue and playlists.

- Queue items have a stable id, who added them and when; edits go by id. A listener may move or
  remove what they queued, not others' items; an item that's gone answers 409. Three people
  editing one queue at once (moves by two, adds by a third) lose or double nothing, and what
  plays stays put.
- Playlists have an owner and a visibility: private (only the owner), shared (others play it),
  collaborative (others add, and reorder as their role allows). Playlists from before accounts
  are the household's (shared, admins edit them). Entries have ids and who added them; adds by
  two people at once all arrive.
"""
import json, os, random, threading, time, urllib.error, urllib.request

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


def req(path, method="GET", body=None, cookie=None):
    h = {"content-type": "application/json"}
    if cookie:
        h["cookie"] = cookie
    data = json.dumps(body).encode() if body is not None else None
    r = urllib.request.Request(B + path, data=data, method=method, headers=h)
    try:
        res = urllib.request.urlopen(r, timeout=15)
        t = res.read()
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
        if fn():
            return True
        time.sleep(0.15)
    return False


# ---- a playlist from before there are users: the household's
albums = req("/api/albums")[1]
long = next(a for a in albums if a["title"] == "Long Tones")
others = [a for a in albums if a["title"] != "Long Tones"]
tracks = [t["id"] for a in albums for t in req(f"/api/albums/{a['id']}")[1]["tracks"]]
house = req("/api/playlists", "POST", {"name": "Household", "track_ids": tracks[:3]})[1]["id"]

# ---- people
_, _, h = req("/api/setup", "POST", {"name": "Admin", "password": "admin-pass-1"})
admin = h.get("set-cookie").split(";")[0]
ids = {}
for name, role in [("Uma", "user"), ("Vic", "user"), ("Leo", "listener")]:
    ids[name] = req("/api/users", "POST", {"name": name, "role": role, "password": f"{name.lower()}-pass-1"}, cookie=admin)[1]["id"]


def login(name):
    return req("/api/login", "POST", {"name": name, "password": f"{name.lower()}-pass-1"})[2].get("set-cookie").split(";")[0]


uma, vic, leo = login("Uma"), login("Vic"), login("Leo")

# ---- the queue
zid = next(o["zone_id"] for o in req("/api/outputs", cookie=admin)[1] if o["kind"] == "null")
z = lambda: req(f"/api/zones/{zid}", cookie=admin)[1]
req(f"/api/zones/{zid}/queue", "POST", {"album_id": long["id"], "mode": "replace"}, cookie=uma)
wait(lambda: z()["state"] == "playing")
q = z()["queue"]
check("queued items get an id, who added them and when", len(q) == 3 and len({i["uid"] for i in q}) == 3 and all(i["added_by"] == ids["Uma"] and i["added_by_name"] == "Uma" and i["added_at"] > 0 for i in q), q[0])
req(f"/api/zones/{zid}/queue", "POST", {"album_id": others[0]["id"], "mode": "append"}, cookie=leo)
wait(lambda: len(z()["queue"]) > 3)
q = z()["queue"]
leos = [i["uid"] for i in q if i.get("added_by") == ids["Leo"]]
umas = [i["uid"] for i in q if i.get("added_by") == ids["Uma"]]
check("a listener's additions are theirs", len(leos) >= 2, q)
code, _, _ = req(f"/api/zones/{zid}/queue/item/{leos[-1]}", "DELETE", cookie=leo)
check("a listener removes what they queued", code == 204 and wait(lambda: leos[-1] not in [i["uid"] for i in z()["queue"]]))
code, body, _ = req(f"/api/zones/{zid}/queue/item/{umas[1]}", "DELETE", cookie=leo)
check("…but not what others queued", code == 403 and "reorder" in body["error"], (code, body))
check("…and moves their own item (to the top of what's left: after the playing one)", req(f"/api/zones/{zid}/queue/move_item", "POST", {"uid": leos[0], "after": umas[0]}, cookie=leo)[0] == 204
      and wait(lambda: [i["uid"] for i in z()["queue"]][1] == leos[0]))
check("a guest owns nothing", req(f"/api/zones/{zid}/queue/item/{leos[0]}", "DELETE")[0] == 403)
check("a user may remove anyone's item", req(f"/api/zones/{zid}/queue/item/{leos[0]}", "DELETE", cookie=uma)[0] == 204 and wait(lambda: leos[0] not in [i["uid"] for i in z()["queue"]]))
code, body, _ = req(f"/api/zones/{zid}/queue/item/{leos[0]}", "DELETE", cookie=uma)
check("an item that's gone: 409, says so", code == 409 and "isn't in the queue any more" in body["error"], (code, body))
check("…moving after one that's gone too", req(f"/api/zones/{zid}/queue/move_item", "POST", {"uid": umas[1], "after": leos[0]}, cookie=uma)[0] == 409)

# three people at once: two move items around, one adds
for a in others:
    req(f"/api/zones/{zid}/queue", "POST", {"album_id": a["id"], "mode": "append"}, cookie=admin)
time.sleep(0.5)
start = z()
playing = start["queue"][start["index"]]["uid"]
before = [i["uid"] for i in start["queue"]]
errs = []


def mover(cookie, seed):
    rnd = random.Random(seed)
    for _ in range(15):
        cur = [i["uid"] for i in z()["queue"]]
        uid, after = rnd.choice(cur), rnd.choice([None] + cur)
        if after == uid:
            continue
        code = req(f"/api/zones/{zid}/queue/move_item", "POST", {"uid": uid, "after": after}, cookie=cookie)[0]
        if code not in (204, 409):
            errs.append(code)


def adder():
    for _ in range(5):
        if req(f"/api/zones/{zid}/queue", "POST", {"track_ids": tracks[:2], "mode": "append"}, cookie=vic)[0] != 200:
            errs.append("add")


ts = [threading.Thread(target=mover, args=(admin, 1)), threading.Thread(target=mover, args=(uma, 2)), threading.Thread(target=adder)]
[t.start() for t in ts]
[t.join() for t in ts]
time.sleep(0.6)
end = z()
after = [i["uid"] for i in end["queue"]]
check("three people editing one queue at once: nothing lost, nothing doubled", not errs and len(after) == len(before) + 10 and len(set(after)) == len(after) and set(before) <= set(after),
      (errs, len(before), len(after), len(set(after))))
check("…and what plays stayed what plays", end["queue"][end["index"]]["uid"] == playing and end["state"] == "playing", (end["index"], playing))
req(f"/api/zones/{zid}/control", "POST", {"action": "stop"}, cookie=admin)

# ---- playlists
pls = lambda c: {p["id"]: p for p in req("/api/playlists", cookie=c)[1]}
hp = pls(uma)[house]
check("a playlist from before accounts: the household's, shared", hp["owner"] is None and hp["visibility"] == "shared" and hp["can"] == {"see": True, "edit": False, "add": False, "reorder": False}, hp)
check("…a user may play it but not rename it; an admin may", req(f"/api/playlists/{house}", "PATCH", {"name": "X"}, cookie=uma)[0] == 403 and req(f"/api/playlists/{house}", "PATCH", {"name": "Our songs"}, cookie=admin)[0] == 204)
code, body, _ = req("/api/playlists", "POST", {"name": "Uma's mix", "track_ids": tracks[:2]}, cookie=uma)
mix = body["id"]
p = pls(leo)[mix]
check("a user's new playlist: theirs, shared", p["owner"] == ids["Uma"] and p["owner_name"] == "Uma" and p["visibility"] == "shared" and pls(uma)[mix]["mine"], p)
check("…a listener sees it and plays it, but can't add to it", p["can"]["see"] and not p["can"]["add"] and req(f"/api/playlists/{mix}/tracks", "POST", {"track_ids": tracks[:1]}, cookie=leo)[0] == 403
      and req(f"/api/zones/{zid}/queue", "POST", {"playlist_id": mix, "mode": "replace"}, cookie=leo)[0] == 200)
check("a listener can't make playlists", req("/api/playlists", "POST", {"name": "Nope"}, cookie=leo)[0] == 403)
req(f"/api/playlists/{mix}", "PATCH", {"visibility": "private"}, cookie=uma)
check("private: gone for everyone else, also for admins", mix not in pls(leo) and mix not in pls(admin) and req(f"/api/playlists/{mix}", cookie=vic)[0] == 404
      and req(f"/api/zones/{zid}/queue", "POST", {"playlist_id": mix, "mode": "append"}, cookie=leo)[0] == 404)
check("…but there for its owner", mix in pls(uma))
check("only the owner (or an admin) changes the visibility", req(f"/api/playlists/{mix}", "PATCH", {"visibility": "shared"}, cookie=vic)[0] == 404 and req(f"/api/playlists/{mix}", "PATCH", {"visibility": "nonsense"}, cookie=uma)[0] == 400)
req(f"/api/playlists/{mix}", "PATCH", {"visibility": "collaborative"}, cookie=uma)
check("collaborative: a listener adds to it", req(f"/api/playlists/{mix}/tracks", "POST", {"track_ids": tracks[2:4]}, cookie=leo)[0] == 200)
entries = req(f"/api/playlists/{mix}", cookie=leo)[1]["tracks"]
mine = [e for e in entries if e.get("added_by") == ids["Leo"]]
umas_e = [e for e in entries if e.get("added_by") == ids["Uma"]]
check("…entries have ids and who added them", len(mine) == 2 and all(e["mine"] and e["added_by_name"] == "Leo" for e in mine) and len({e["entry"] for e in entries}) == len(entries), entries)
check("…the listener removes their own entry, not others'", req(f"/api/playlists/{mix}/entries/{mine[1]['entry']}", "DELETE", cookie=leo)[0] == 204
      and req(f"/api/playlists/{mix}/entries/{umas_e[0]['entry']}", "DELETE", cookie=leo)[0] == 403)
check("…moves their own to the top, not others'", req(f"/api/playlists/{mix}/move_entry", "POST", {"uid": mine[0]["entry"], "after": None}, cookie=leo)[0] == 204
      and req(f"/api/playlists/{mix}", cookie=uma)[1]["tracks"][0]["entry"] == mine[0]["entry"]
      and req(f"/api/playlists/{mix}/move_entry", "POST", {"uid": umas_e[0]["entry"], "after": None}, cookie=leo)[0] == 403)
check("another user may reorder a collaborative playlist, but not rename it", req(f"/api/playlists/{mix}/move_entry", "POST", {"uid": umas_e[0]["entry"], "after": None}, cookie=vic)[0] == 204
      and req(f"/api/playlists/{mix}", "PATCH", {"name": "Vic's now"}, cookie=vic)[0] == 403)
code, body, _ = req(f"/api/playlists/{mix}/entries/{mine[1]['entry']}", "DELETE", cookie=uma)
check("an entry that's gone: 409", code == 409 and "isn't in the playlist any more" in body["error"], (code, body))
n0 = len(req(f"/api/playlists/{mix}", cookie=uma)[1]["tracks"])
errs = []


def add_many(cookie):
    for i in range(10):
        code, body, _ = req(f"/api/playlists/{mix}/tracks", "POST", {"track_ids": [tracks[i % len(tracks)]]}, cookie=cookie)
        if code != 200:
            errs.append((cookie[:20], code, str(body)[:120]))


ts = [threading.Thread(target=add_many, args=(c,)) for c in (uma, leo)]
[t.start() for t in ts]
[t.join() for t in ts]
entries = req(f"/api/playlists/{mix}", cookie=uma)[1]["tracks"]
check("two people adding at once: all twenty arrive, each once", not errs and len(entries) == n0 + 20 and len({e["entry"] for e in entries}) == len(entries), (errs, n0, len(entries)))
check("an admin may rename someone's shared playlist", req(f"/api/playlists/{mix}", "PATCH", {"name": "Uma's mix (tidy)"}, cookie=admin)[0] == 204)
check("only the owner or an admin deletes it", req(f"/api/playlists/{mix}", "DELETE", cookie=vic)[0] == 403 and req(f"/api/playlists/{mix}", "DELETE", cookie=uma)[0] == 204 and mix not in pls(admin))

print(json.dumps({"ok": ok, "fail": fail}))
