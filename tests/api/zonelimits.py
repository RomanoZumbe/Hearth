"""Multi-user phase 7: zone permissions and limits (two silent virtual outputs).

- Only admins read and change the rules; bad rules are refused.
- A speaker someone may only look at: no playing, pausing, adding, volume, grouping (clear
  messages); reading still works; other speakers are fine.
- The highest volume (zone and speaker volume; turning down is fine), a person's own rule over
  their role's, guests as listeners, admins never limited.
- Quiet hours (around now): a lower volume, no playing (pausing and stopping still work);
  outside them, the normal limits.
- /api/me gives each person the rules that apply to them.
"""
import datetime, json, os, time, urllib.error, urllib.request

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
ids = {}
for name, role in [("Uma", "user"), ("Leo", "listener"), ("Kim", "listener")]:
    ids[name] = req("/api/users", "POST", {"name": name, "role": role, "password": f"{name.lower()}-pass-1"}, cookie=admin)[1]["id"]
login = lambda n: req("/api/login", "POST", {"name": n, "password": f"{n.lower()}-pass-1"})[2].get("set-cookie").split(";")[0]
uma, leo, kim = login("Uma"), login("Leo"), login("Kim")

outs = sorted([o for o in req("/api/outputs", cookie=admin)[1] if o["kind"] == "null"], key=lambda o: o["name"])
o1, o2 = outs[0], outs[1]
z1, z2 = o1["zone_id"], o2["zone_id"]
zone = lambda zid: req(f"/api/zones/{zid}", cookie=admin)[1]
albums = req("/api/albums", cookie=admin)[1]
long = next(a for a in albums if a["title"] == "Long Tones")
other = next(a for a in albums if a["title"] != "Long Tones")
limits = lambda rules, c=admin: req("/api/zone-limits", "PUT", {"rules": rules}, cookie=c)
control = lambda zid, c, **b: req(f"/api/zones/{zid}/control", "POST", b, cookie=c)
vol = lambda zid, v, c: control(zid, c, action="volume", volume=v)

# ---- the rules: admins only, checked
check("only admins read the rules", req("/api/zone-limits", cookie=uma)[0] == 403 and req("/api/zone-limits", cookie=admin)[1] == {"rules": []})
check("only admins change them", limits([], uma)[0] == 403)
code, body, _ = limits([{"who": "role:admin", "output": o1["id"]}])
check("an unknown target is refused", code == 400 and "role:admin" in body["error"], body)
code, body, _ = limits([{"who": "role:listener", "output": o1["id"], "quiet": {"from": "8pm", "to": "07:00"}}])
check("quiet hours need real times", code == 400 and "20:00" in body["error"], body)
code, body, _ = limits([{"who": "role:listener", "output": o1["id"], "max_volume": 101}])
check("volumes go up to 100", code == 400, body)

# ---- view only: listeners may only look at speaker 2
code, body, _ = limits([{"who": "role:listener", "output": o2["id"], "control": False}])
check("a rule saved", code == 200 and body["rules"] == [{"who": "role:listener", "output": o2["id"], "control": False}], body)
code, body, _ = req(f"/api/zones/{z2}/queue", "POST", {"album_id": other["id"], "mode": "replace"}, cookie=leo)
check("view only: a listener can't play there, and is told", code == 403 and "only look at" in body["error"] and body.get("limit") is True, body)
check("…nor add", req(f"/api/zones/{z2}/queue", "POST", {"album_id": other["id"], "mode": "append"}, cookie=leo)[0] == 403)
req(f"/api/zones/{z2}/queue", "POST", {"album_id": long["id"], "mode": "replace"}, cookie=admin)
wait(lambda: zone(z2)["state"] == "playing")
check("…nor pause what plays there", control(z2, leo, action="pause")[0] == 403 and zone(z2)["state"] == "playing")
check("…nor change the speaker's volume", req(f"/api/outputs/{o2['id']}/volume", "POST", {"volume": 10}, cookie=leo)[0] == 403)
check("…but may look at it", req(f"/api/zones/{z2}", cookie=leo)[0] == 200)
check("users aren't limited by the listeners' rule", control(z2, uma, action="pause")[0] == 204 and wait(lambda: zone(z2)["state"] == "paused"))
check("speaker 1 is fine for the listener", req(f"/api/zones/{z1}/queue", "POST", {"album_id": long["id"], "mode": "replace"}, cookie=leo)[0] == 200 and wait(lambda: zone(z1)["state"] == "playing"))
code, body, _ = req(f"/api/zones/{z1}/group", "POST", {"zones": [z2]}, cookie=leo)
check("grouping in a view-only speaker is refused (for users that's their role anyway)", code == 403, body)
code, body, _ = req("/api/zones/{}/transfer".format(z1), "POST", {"to": z2}, cookie=uma)
check("moving playback is checked against the other zone's limits (users may)", code == 204, body)
wait(lambda: zone(z2)["state"] == "playing")
control(z2, admin, action="stop")

# ---- the highest volume; a person's own rule; guests are listeners; admins never limited
limits([
    {"who": "role:listener", "output": o1["id"], "max_volume": 40},
    {"who": f"user:{ids['Kim']}", "output": o1["id"], "max_volume": 70},
])
# listeners may not change the volume by default: let them for this part
perm = req("/api/permissions", cookie=admin)[1]["matrix"]
req("/api/permissions", "PUT", {"user": perm["user"], "listener": perm["listener"] + ["control"]}, cookie=admin)
vol(z1, 30, admin)
code, body, _ = vol(z1, 60, leo)
check("above the highest volume: refused, saying how high", code == 403 and "most you may set" in body["error"] and "40" in body["error"], body)
check("up to it: fine", vol(z1, 40, leo)[0] == 204 and wait(lambda: zone(z1)["outputs"][0]["volume"] == 40))
code, body, _ = req(f"/api/outputs/{o1['id']}/volume", "POST", {"volume": 55}, cookie=leo)
check("the speaker's own volume too", code == 403 and "40" in body["error"], body)
check("…also as a step up", req(f"/api/outputs/{o1['id']}/volume", "POST", {"delta": 5}, cookie=leo)[0] == 403)
check("a person's own rule wins over their role's", vol(z1, 70, kim)[0] == 204 and vol(z1, 71, kim)[0] == 403)
check("turning down from above the limit is fine", vol(z1, 60, leo)[0] == 204 and wait(lambda: zone(z1)["outputs"][0]["volume"] == 60))
check("admins are never limited", vol(z1, 90, admin)[0] == 204)
vol(z1, 30, admin)
me = req("/api/me", cookie=leo)[1]
check("/api/me: the rules that apply to the listener, per speaker", me["limits"] == {o1["id"]: {"who": "role:listener", "output": o1["id"], "control": True, "max_volume": 40}}, me.get("limits"))
check("…Kim gets her own", req("/api/me", cookie=kim)[1]["limits"][o1["id"]]["max_volume"] == 70)
check("…admins none", req("/api/me", cookie=admin)[1]["limits"] == {})

# ---- quiet hours around now: volume 20, no playing
now = datetime.datetime.now()
hm = lambda d: d.strftime("%H:%M")
around = {"from": hm(now - datetime.timedelta(hours=1)), "to": hm(now + datetime.timedelta(hours=1)), "max_volume": 20, "no_play": True}
limits([{"who": "role:listener", "output": o1["id"], "max_volume": 40, "quiet": around}])
control(z1, admin, action="stop")
wait(lambda: zone(z1)["state"] == "stopped")
code, body, _ = req(f"/api/zones/{z1}/queue", "POST", {"album_id": long["id"], "mode": "replace"}, cookie=leo)
check("quiet hours: no playing, until when", code == 403 and "quiet hours" in body["error"] and around["to"] in body["error"], body)
check("…not resuming either", control(z1, leo, action="play")[0] == 403 and control(z1, leo, action="play_pause")[0] == 403)
req(f"/api/zones/{z1}/queue", "POST", {"album_id": long["id"], "mode": "replace"}, cookie=admin)
wait(lambda: zone(z1)["state"] == "playing")
check("…nor skipping", control(z1, leo, action="next")[0] == 403)
code, body, _ = vol(z1, 35, leo)
check("…the volume capped lower, saying it's quiet hours", code == 403 and "20" in body["error"] and "quiet hours" in body["error"], body)
check("…pausing works", control(z1, leo, action="play_pause")[0] == 204 and wait(lambda: zone(z1)["state"] == "paused"))
check("…and stopping", control(z1, leo, action="stop")[0] == 204)
check("…a lower volume works", vol(z1, 15, leo)[0] == 204)
outside = {"from": hm(now + datetime.timedelta(hours=2)), "to": hm(now + datetime.timedelta(hours=3)), "max_volume": 20, "no_play": True}
limits([{"who": "role:listener", "output": o1["id"], "max_volume": 40, "quiet": outside}])
check("outside quiet hours: playing again, up to the normal limit", req(f"/api/zones/{z1}/queue", "POST", {"album_id": long["id"], "mode": "replace"}, cookie=leo)[0] == 200 and vol(z1, 40, leo)[0] == 204)
control(z1, admin, action="stop")

# guests count as listeners (the guest allowance is on by default; the tests come from 127.0.0.1)
limits([{"who": "role:listener", "output": o1["id"], "control": False}])
code, body, _ = req(f"/api/zones/{z1}/queue", "POST", {"album_id": other["id"], "mode": "append"})
check("guests count as listeners", code == 403 and "only look at" in body["error"], (code, body))
limits([])
wait(lambda: zone(z1)["state"] == "stopped")
check("no rules: the listener plays again", req(f"/api/zones/{z1}/queue", "POST", {"album_id": other["id"], "mode": "replace"}, cookie=leo)[0] == 200)
control(z1, admin, action="stop")
req("/api/permissions", "PUT", perm, cookie=admin)

print(json.dumps({"ok": ok, "fail": fail}))
