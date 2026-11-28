"""Multi-user phase 10: shared listening sessions (silent virtual outputs; the server runs with
HEARTH_SESSION_END_SECS=6 and HEARTH_SESSION_IDLE_SECS=10).

- Joining and leaving; the first is the host; joining another zone leaves the first; guests
  can't join; a view-only zone can still be joined.
- A play counts for everyone there: started by one, listened along by the others (the plays
  list and the reports, "started" and "along" apart; the people report counts both).
- The host's album EQ applies to everything played there.
- Party mode: turns only between people who are there (their requests first).
- A session ends when its zone stays stopped; idle people drop out.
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


def wait(fn, t=10):
    end = time.time() + t
    while time.time() < end:
        v = fn()
        if v:
            return v
        time.sleep(0.2)
    return fn()


_, _, h = req("/api/setup", "POST", {"name": "Admin", "password": "admin-pass-1"})
admin = h.get("set-cookie").split(";")[0]
ids = {}
for name, role in [("Uma", "user"), ("Leo", "user"), ("Kim", "listener")]:
    ids[name] = req("/api/users", "POST", {"name": name, "role": role, "password": f"{name.lower()}-pass-1"}, cookie=admin)[1]["id"]
login = lambda n: req("/api/login", "POST", {"name": n, "password": f"{n.lower()}-pass-1"})[2].get("set-cookie").split(";")[0]
uma, leo, kim = login("Uma"), login("Leo"), login("Kim")

outs = sorted([o for o in req("/api/outputs", cookie=admin)[1] if o["kind"] == "null"], key=lambda o: o["name"])
z1, z2 = outs[0]["zone_id"], outs[1]["zone_id"]
zone = lambda zid: req(f"/api/zones/{zid}", cookie=admin)[1]
members = lambda zid: [m["name"] for m in (zone(zid).get("session") or {}).get("members", [])]
albums = req("/api/albums", cookie=admin)[1]
long = next(a for a in albums if a["title"] == "Long Tones")
other = next(a for a in albums if a["title"] != "Long Tones")
otracks = req(f"/api/albums/{other['id']}", cookie=admin)[1]["tracks"]
join = lambda zid, c: req(f"/api/zones/{zid}/listen", "POST", cookie=c)
leave = lambda zid, c: req(f"/api/zones/{zid}/listen", "DELETE", cookie=c)

# ---- joining
check("a guest can't join", join(z1, None)[0] == 403)
code, body, _ = join(z1, leo)
check("Leo joins: he's the host", code == 200 and body["host"] == ids["Leo"] and members(z1) == ["Leo"], body)
join(z1, uma)
s = zone(z1)["session"]
check("Uma joins: both there, Leo still the host, in the zone's snapshot", [m["name"] for m in s["members"]] == ["Leo", "Uma"] and s["members"][0]["host"] and not s["members"][1]["host"], s)
check("…saying it again changes nothing", join(z1, uma)[0] == 200 and members(z1) == ["Leo", "Uma"])
join(z2, uma)
check("joining another zone leaves the first", members(z1) == ["Leo"] and members(z2) == ["Uma"])
check("leaving", leave(z2, uma)[0] == 204 and zone(z2).get("session") is None)
check("…leaving where you aren't: refused", leave(z2, uma)[0] == 409)
req("/api/zone-limits", "PUT", {"rules": [{"who": "role:user", "output": outs[0]["id"], "control": False}]}, cookie=admin)
check("a zone you may only look at can still be joined", join(z1, uma)[0] == 200 and members(z1) == ["Leo", "Uma"])
req("/api/zone-limits", "PUT", {"rules": []}, cookie=admin)

# ---- the host's EQ applies to what plays there
req("/api/eq/assignments", "PUT", {"album_id": long["id"], "output_id": outs[0]["id"], "eq": {"enabled": True, "preamp_db": -3, "auto_preamp": False, "bands": []}, "label": "Leo's room", "for": "me"}, cookie=leo)
req(f"/api/zones/{z1}/queue", "POST", {"album_id": long["id"], "mode": "replace"}, cookie=uma)
wait(lambda: zone(z1)["state"] == "playing")
check("Uma starts the album: her item", zone(z1)["now_playing"]["added_by"] == ids["Uma"])
r = req(f"/api/eq/assignments/track/{zone(z1)['now_playing']['track_id']}?user={ids['Leo']}", cookie=uma)[1]
step = wait(lambda: next((st for o in (zone(z1).get("signal_path") or {}).get("outputs", []) for st in o.get("steps", []) if "Leo's room" in st.get("label", "")), None), 12)
check("…the host's own album EQ applies (the quality chain: 'Leo's Leo's room')", step is not None and "Leo's" in step["label"], (step, zone(z1).get("signal_path")))

# ---- plays count for everyone there
time.sleep(3)
req(f"/api/zones/{z1}/control", "POST", {"action": "stop"}, cookie=uma)
time.sleep(0.8)
plays_of = lambda c: req("/api/plays?user=me", cookie=c)[1]
p_leo = wait(lambda: next((p for p in plays_of(leo) if p["album"] == "Long Tones"), None))
check("Leo's history has the play, started by Uma, listened along", p_leo and p_leo["user_id"] == ids["Uma"] and ids["Leo"] in p_leo.get("along", []), p_leo)
p_uma = next((p for p in plays_of(uma) if p["album"] == "Long Tones"), None)
check("…Uma's: hers, Leo listened along (not her)", p_uma and p_uma["user_id"] == ids["Uma"] and p_uma.get("along") == [ids["Leo"]], p_uma)
check("Kim (not there) doesn't have it", not any(p["album"] == "Long Tones" for p in plays_of(kim)))
rep = lambda c, how="": req(f"/api/reports/top?by=album&measure=time{how}", cookie=c)[1]["rows"]
check("reports: Leo's include it", any(r["label"] == "Long Tones" and r["time_ms"] > 0 for r in rep(leo)))
check("…'listened along' only: there", any(r["label"] == "Long Tones" for r in rep(leo, "&how=along")))
check("…'started' only: not there", not any(r["label"] == "Long Tones" for r in rep(leo, "&how=started")))
check("…Uma started it", any(r["label"] == "Long Tones" for r in rep(uma, "&how=started")) and not rep(uma, "&how=along"))
check("a bad 'how' is refused", req("/api/reports/top?how=maybe", cookie=leo)[0] == 400)
people = req("/api/reports/people", cookie=admin)[1]["people"]
uma_row = next((p for p in people if p["user_id"] == ids["Uma"]), {})
check("the people report: Uma's plays, and how many she listened along to", uma_row.get("along") == 0 and uma_row.get("time_ms", 0) > 0, people)

# ---- party: turns among the people there
req(f"/api/zones/{z1}/queue", "POST", {"album_id": long["id"], "mode": "replace"}, cookie=admin)
wait(lambda: zone(z1)["state"] == "playing")
join(z1, leo)
join(z1, uma)
req(f"/api/zones/{z1}/party", "PUT", {"on": True, "from": "everyone", "auto_approve": True}, cookie=admin)
# Kim (not there) asks first, then Leo (there): Leo's turn comes first. The first approved
# request is promoted straight away as the next track, so ask twice each.
for c in (kim, kim):
    req(f"/api/zones/{z1}/queue", "POST", {"track_ids": [otracks[0]["id"]], "mode": "append"}, cookie=c)
time.sleep(0.5)
for c in (leo, leo):
    req(f"/api/zones/{z1}/queue", "POST", {"track_ids": [otracks[1]["id"]], "mode": "append"}, cookie=c)
up = wait(lambda: zone(z1).get("party", {}).get("upcoming"))
order = lambda: [u["by_name"] for u in zone(z1)["party"]["upcoming"]]
check("party mode: the people there come first (Leo's two, then Kim's second)", wait(lambda: order() == ["Leo", "Leo", "Kim"]), order())
leave(z1, leo)
leave(z1, uma)
check("…nobody there: plain turns again (Leo's first, Kim's second, Leo's second)", wait(lambda: order() == ["Leo", "Kim", "Leo"]), order())
req(f"/api/zones/{z1}/party", "PUT", {"on": False}, cookie=admin)

# ---- ending: a stopped zone, idle people
join(z1, leo)
req(f"/api/zones/{z1}/control", "POST", {"action": "stop"}, cookie=admin)
check("a session ends when its zone stays stopped", wait(lambda: zone(z1).get("session") is None, 10))
req(f"/api/zones/{z2}/queue", "POST", {"album_id": long["id"], "mode": "replace"}, cookie=admin)
wait(lambda: zone(z2)["state"] == "playing")
join(z2, uma)
join(z2, leo)
check("starting the album made the admin a listener; then both joined", members(z2) == ["Admin", "Uma", "Leo"], members(z2))
for _ in range(12):  # Leo keeps saying he's there; the others don't
    time.sleep(1)
    join(z2, leo)
check("idle people drop out; the next one is the host", members(z2) == ["Leo"] and zone(z2)["session"]["host"] == ids["Leo"], zone(z2).get("session"))
req(f"/api/zones/{z2}/control", "POST", {"action": "stop"}, cookie=admin)

# ---- listening by itself: starting playback or adding to the queue
wait(lambda: zone(z1).get("session") is None and zone(z2).get("session") is None, 12)
req(f"/api/zones/{z1}/queue", "POST", {"album_id": long["id"], "mode": "replace"}, cookie=leo)
check("Leo starts an album: he is listening there, the host", wait(lambda: members(z1) == ["Leo"]) and zone(z1)["session"]["host"] == ids["Leo"], zone(z1).get("session"))
req(f"/api/zones/{z1}/queue", "POST", {"track_ids": [otracks[0]["id"]], "mode": "append"}, cookie=uma)
check("Uma adds a track: she is listening too", wait(lambda: members(z1) == ["Leo", "Uma"]), members(z1))
req(f"/api/zones/{z1}/control", "POST", {"action": "pause"}, cookie=leo)
leave(z1, uma)
req(f"/api/zones/{z1}/control", "POST", {"action": "play"}, cookie=uma)
check("Uma presses play: back in", wait(lambda: members(z1) == ["Leo", "Uma"]), members(z1))
req(f"/api/zones/{z1}/control", "POST", {"action": "pause"}, cookie=admin)
check("pausing doesn't make you a listener", "Admin" not in members(z1), members(z1))
req(f"/api/zones/{z1}/control", "POST", {"action": "stop"}, cookie=admin)

print(json.dumps({"ok": ok, "fail": fail}))
