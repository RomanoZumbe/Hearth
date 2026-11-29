"""Multi-user phase 5: party mode and requests (a silent virtual output).

- Who may switch it on; what listeners add becomes a request; users add straight away (unless
  "everyone" requests); admins always do.
- Approving: only approvers (admins, or users if chosen); an approved request waits as the next
  track; auto-approve puts every request in at once (also the waiting ones when switched on).
- Turns: people take turns (counting what of theirs already played), votes reorder within a
  turn, a vote again takes it back; the next request follows when the waiting one starts.
- Taking a request back (own only), an approver skipping one, an idle zone starting a request,
  switching it off (approved requests stay in the queue).
"""
import json, os, time, urllib.error, urllib.request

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
    r = urllib.request.Request(B + path, data=json.dumps(body).encode() if body is not None else None, method=method, headers=h)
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
        v = fn()
        if v:
            return v
        time.sleep(0.15)
    return fn()


_, _, h = req("/api/setup", "POST", {"name": "Admin", "password": "admin-pass-1"})
admin = h.get("set-cookie").split(";")[0]
for name, role in [("Uma", "user"), ("Leo", "listener"), ("Lu", "listener")]:
    req("/api/users", "POST", {"name": name, "role": role, "password": f"{name.lower()}-pass-1"}, cookie=admin)
login = lambda n: req("/api/login", "POST", {"name": n, "password": f"{n.lower()}-pass-1"})[2].get("set-cookie").split(";")[0]
uma, leo, lu = login("Uma"), login("Leo"), login("Lu")

zid = next(o["zone_id"] for o in req("/api/outputs", cookie=admin)[1] if o["kind"] == "null")
z = lambda: req(f"/api/zones/{zid}", cookie=admin)[1]
albums = req("/api/albums", cookie=admin)[1]
long = next(a for a in albums if a["title"] == "Long Tones")
tracks = [t for a in albums for t in req(f"/api/albums/{a['id']}", cookie=admin)[1]["tracks"]]
tid = {t["title"] + "|" + t["album"]: t["id"] for t in tracks}
pick = [t["id"] for t in tracks if t["album"] != "Long Tones"]
add = lambda c, track: req(f"/api/zones/{zid}/queue", "POST", {"track_ids": [track], "mode": "append"}, cookie=c)
party = lambda body, c=admin: req(f"/api/zones/{zid}/party", "PUT", body, cookie=c)

req(f"/api/zones/{zid}/queue", "POST", {"album_id": long["id"], "mode": "replace"}, cookie=admin)
wait(lambda: z()["state"] == "playing")
check("only those who may replace switch party mode on", party({"on": True}, leo)[0] == 403 and party({"on": True}, uma)[0] == 403)
code, info, _ = party({"on": True})
check("party mode on: requests from listeners, approved by admins, not automatically", code == 200 and info == {"from": "listeners", "auto_approve": False, "approvers": "admins", "pending": [], "upcoming": []}, info)
n0 = len(z()["queue"])
code, body, _ = add(leo, pick[0])
p = z()["party"]
check("a listener's addition becomes a waiting request", code == 200 and body["requested"] and body["waiting"] is True and len(z()["queue"]) == n0 and len(p["pending"]) == 1 and p["pending"][0]["by_name"] == "Leo", (body, p))
code, body, _ = add(uma, pick[1])
check("a user adds straight away", code == 200 and "requested" not in body and wait(lambda: len(z()["queue"]) == n0 + 1))
rid = p["pending"][0]["id"]
check("approving is for approvers (admins here)", req(f"/api/zones/{zid}/party/requests/{rid}/approve", "POST", cookie=leo)[0] == 403 and req(f"/api/zones/{zid}/party/requests/{rid}/approve", "POST", cookie=uma)[0] == 403)
check("…an admin approves: it waits as the next track", req(f"/api/zones/{zid}/party/requests/{rid}/approve", "POST", cookie=admin)[0] == 204
      and wait(lambda: (lambda zz: zz["queue"][zz["index"] + 1]["track_id"] == pick[0] and not zz["party"]["pending"] and not zz["party"]["upcoming"])(z())))
promoted_uid = (lambda zz: zz["queue"][zz["index"] + 1]["uid"])(z())

# ---- turns and votes (auto-approve: everything goes in)
party({"on": True, "auto_approve": True})
t1, t2, t3, u1, u2, g1 = pick[2 % len(pick)], pick[3 % len(pick)], pick[4 % len(pick)], pick[5 % len(pick)], pick[6 % len(pick)], pick[7 % len(pick)]
ids = {}
for name, c, tr in [("t1", leo, t1), ("t2", leo, t2), ("t3", leo, t3), ("u1", lu, u1), ("u2", lu, u2), ("g1", None, g1)]:
    code, body, _ = add(c, tr)
    ids[name] = body["requested"]
    check(f"auto-approve: {name} goes straight in", code == 200 and body["waiting"] is False) if name == "t1" else None
up = lambda: [r["id"] for r in z()["party"]["upcoming"]]
names = lambda: [next(k for k, v in ids.items() if v == i) for i in up()]
check("people take turns: Lu and the guest first (one of Leo's already played), then Leo, Lu, Leo, Leo", names() == ["u1", "g1", "t1", "u2", "t2", "t3"], names())
check("…the first approved one still waits as the next track", (lambda zz: zz["queue"][zz["index"] + 1]["uid"] == promoted_uid)(z()))
code, body, _ = req(f"/api/zones/{zid}/party/requests/{ids['u2']}/vote", "POST", cookie=leo)
check("a vote moves a request ahead within its turn", code == 200 and body["voted"] is True and names() == ["u1", "g1", "u2", "t1", "t2", "t3"], names())
check("…once per person: voting again takes it back", req(f"/api/zones/{zid}/party/requests/{ids['u2']}/vote", "POST", cookie=leo)[1]["voted"] is False and names() == ["u1", "g1", "t1", "u2", "t2", "t3"])
req(f"/api/zones/{zid}/party/requests/{ids['u2']}/vote", "POST")  # a guest votes too
check("…guests vote as well", z()["party"]["upcoming"][2]["votes"] == 1 and names() == ["u1", "g1", "u2", "t1", "t2", "t3"], z()["party"]["upcoming"])
check("taking back: only your own", req(f"/api/zones/{zid}/party/requests/{ids['t1']}", "DELETE", cookie=lu)[0] == 403
      and req(f"/api/zones/{zid}/party/requests/{ids['u2']}", "DELETE", cookie=lu)[0] == 204 and "u2" not in names())
check("an approver skips one", req(f"/api/zones/{zid}/party/requests/{ids['t3']}", "DELETE", cookie=admin)[0] == 204 and names() == ["u1", "g1", "t1", "t2"])
check("a request that's gone: 409", req(f"/api/zones/{zid}/party/requests/{ids['t3']}/vote", "POST", cookie=leo)[0] == 409)
# the waiting request's turn comes: the next one follows
req(f"/api/zones/{zid}/control", "POST", {"action": "next"}, cookie=admin)
check("its turn: the waiting request plays, the next in turn follows as the next track", wait(lambda: (lambda zz: zz["queue"][zz["index"]]["uid"] == promoted_uid and zz["queue"][zz["index"] + 1]["track_id"] == u1)(z()))
      and names() == ["g1", "t1", "t2"], (z()["index"], names()))

# ---- settings
party({"on": True, "from": "everyone", "auto_approve": False, "approvers": "users"})
code, body, _ = add(uma, pick[0])
check("'everyone' requests: a user's addition waits too", code == 200 and body["waiting"] is True)
check("…and users may approve now", req(f"/api/zones/{zid}/party/requests/{body['requested']}/approve", "POST", cookie=uma)[0] == 204)
code, body, _ = add(admin, pick[1])
check("admins always add straight away", code == 200 and "requested" not in body)
pending = add(lu, pick[2])[1]["requested"]
check("switching auto-approve on lets in what waits", party({"on": True, "auto_approve": True})[1]["pending"] == [] and pending in up())


def settled():
    # queue and upcoming requests from one snapshot, once they've settled (what auto-approve let
    # in may still be moving between them)
    last, same, snap = None, 0, None
    for _ in range(40):
        snap = z()
        cur = (len(snap["queue"]), len(snap.get("party", {}).get("upcoming", [])))
        same = same + 1 if cur == last else 0
        if same >= 3:
            break
        last = cur
        time.sleep(0.1)
    return cur


n1, left = settled()
code, info, _ = party({"on": False})
check("off: approved requests stay, at the end of the queue; the party is gone", code == 200 and info is None and wait(lambda: len(z()["queue"]) == n1 + left) and "party" not in z(), (n1, left, len(z()["queue"])))
check("…a listener adds straight away again", "requested" not in add(leo, pick[0])[1])

# ---- an idle zone starts a request
req(f"/api/zones/{zid}/control", "POST", {"action": "stop"}, cookie=admin)
req(f"/api/zones/{zid}/queue", "DELETE", cookie=admin)
wait(lambda: not z()["queue"])
party({"on": True, "auto_approve": True})
add(leo, tid.get("Tone 1|Long Tones", pick[0]))
check("an idle zone starts playing the first request", wait(lambda: (lambda zz: zz["state"] == "playing" and zz["queue"] and zz["queue"][0]["added_by_name"] == "Leo")(z())), (z()["state"], len(z()["queue"])))
party({"on": False})
req(f"/api/zones/{zid}/control", "POST", {"action": "stop"}, cookie=admin)
check("the voter key in /api/me", req("/api/me", cookie=leo)[1]["voter"].startswith("u:") and req("/api/me")[1]["voter"].startswith("g:"))

print(json.dumps({"ok": ok, "fail": fail}))
