"""Home Assistant plan, phase 1: what apps need from Hearth (two silent virtual outputs).

- /api/status names the server by a stable id; zones carry a `home` speaker that survives
  grouping and ungrouping.
- Link requests: refused before there are users; an app asks (no login), polls, an admin sees
  the code and approves it for a person; the app gets a token once, which acts as that person;
  the linked app is listed and can be unlinked (the token stops working); denying; limits.
- Playing an address (an HTTP audio file) on a zone: replace and append; only http(s).
- Saving a zone's state and putting it back (queue, position, shuffle, speaker volumes).
"""
import http.server, json, os, sys, threading, time, urllib.error, urllib.request

B = os.environ.get("HEARTH_URL", "http://127.0.0.1:9350")
MUSIC = sys.argv[1]
ok = fail = 0


def check(name, cond, info=""):
    global ok, fail
    if cond:
        ok += 1
        print("PASS", name)
    else:
        fail += 1
        print("FAIL", name, info)


def req(path, method="GET", body=None, cookie=None, token=None):
    h = {"content-type": "application/json"}
    if cookie:
        h["cookie"] = cookie
    if token:
        h["authorization"] = f"Bearer {token}"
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


# ---- the server's id, zones' home speakers
st = req("/api/status")[1]
check("status names the server by an id", len(st.get("id", "")) == 16 and st.get("server_name"), st)
check("…the same id each time", req("/api/status")[1]["id"] == st["id"])
outs = sorted([o for o in req("/api/outputs")[1] if o["kind"] == "null"], key=lambda o: o["name"])
o1, o2 = outs[0], outs[1]
zone = lambda zid: req(f"/api/zones/{zid}")[1]
check("each zone's home is its speaker", zone(o1["zone_id"])["home"] == o1["id"] and zone(o2["zone_id"])["home"] == o2["id"])
z1 = o1["zone_id"]
req(f"/api/zones/{z1}/group", "POST", {"zones": [o2["zone_id"]]})
check("grouped: the zone keeps its home", zone(z1)["home"] == o1["id"] and len(zone(z1)["outputs"]) == 2)
req(f"/api/zones/{z1}/ungroup", "POST", {})
homes = lambda: sorted(z["home"] for z in req("/api/zones")[1])
check("ungrouped: every speaker is a home again", wait(lambda: homes() == sorted([o1["id"], o2["id"]])), homes())

# ---- link requests need users
code, body, _ = req("/api/links", "POST", {"app": "Home Assistant", "name": "Test HA"})
check("no users yet: no link requests (nothing to log in to)", code == 409, body)

_, _, h = req("/api/setup", "POST", {"name": "Admin", "password": "admin-pass-1"})
admin = h.get("set-cookie").split(";")[0]
leo_id = req("/api/users", "POST", {"name": "Leo", "role": "user", "password": "leo-pass-1"}, cookie=admin)[1]["id"]
leo = req("/api/login", "POST", {"name": "Leo", "password": "leo-pass-1"})[2].get("set-cookie").split(";")[0]
req("/api/settings/access", "PUT", {"guests": False}, cookie=admin)
check("with users (and no guests), the API wants a login", req("/api/zones")[0] == 401)
check("…status still names the server", req("/api/status")[1].get("id") == st["id"])

code, ask, _ = req("/api/links", "POST", {"app": "Home Assistant", "name": "Test HA"})
check("an app asks without a login", code == 200 and len(ask["code"]) == 6 and ask["code"].isdigit() and ask["poll"] and ask["expires_in"] == 600, ask)
code, p, _ = req(f"/api/links/{ask['id']}?poll={ask['poll']}")
check("…and polls: waiting, with its code", code == 200 and p == {"state": "pending", "code": ask["code"]}, p)
check("…a wrong secret learns nothing", req(f"/api/links/{ask['id']}?poll=nope")[1] == {"state": "expired"})
code, lst, _ = req("/api/links", cookie=admin)
check("the admin sees the request with the same code", code == 200 and [(r["app"], r["name"], r["code"]) for r in lst["pending"]] == [("Home Assistant", "Test HA", ask["code"])], lst)
check("…people who aren't admins don't", req("/api/links", cookie=leo)[0] == 403)
check("…nor can they approve", req(f"/api/links/{ask['id']}/approve", "POST", {"user_id": leo_id}, cookie=leo)[0] == 403)
check("…and nobody without a login", req("/api/links")[0] == 401)
code, ap, _ = req(f"/api/links/{ask['id']}/approve", "POST", {"user_id": leo_id}, cookie=admin)
check("approved for Leo", code == 200 and ap == {"linked": "Home Assistant (Test HA)", "user": "Leo"}, ap)
code, p, _ = req(f"/api/links/{ask['id']}?poll={ask['poll']}")
token = p.get("token")
check("the app gets its token", code == 200 and p["state"] == "approved" and token and p["user"] == "Leo", p)
check("…only once", req(f"/api/links/{ask['id']}?poll={ask['poll']}")[1] == {"state": "expired"})
me = req("/api/me", token=token)[1]
check("the token acts as Leo", req("/api/zones", token=token)[0] == 200 and me["who"]["kind"] == "user" and me["who"]["user"]["name"] == "Leo", me)
check("…with Leo's rights (no admin pages)", req("/api/users", token=token)[0] == 403)
lst = req("/api/links", cookie=admin)[1]
check("listed as a linked app, with its person", lst["pending"] == [] and [(l["label"], l["user"]) for l in lst["linked"]] == [("Home Assistant (Test HA)", "Leo")], lst)
code, _, _ = req(f"/api/linked/{lst['linked'][0]['id']}", "DELETE", cookie=admin)
check("unlinked: the token stops working", code == 204 and req("/api/zones", token=token)[0] == 401 and req("/api/links", cookie=admin)[1]["linked"] == [])

ask2 = req("/api/links", "POST", {"app": "Home Assistant"})[1]
check("denying", req(f"/api/links/{ask2['id']}", "DELETE", cookie=admin)[0] == 204 and req(f"/api/links/{ask2['id']}?poll={ask2['poll']}")[1] == {"state": "denied"})
check("an app must say who it is", req("/api/links", "POST", {"app": "  "})[0] == 400)
codes = [req("/api/links", "POST", {"app": f"App {i}"})[0] for i in range(4)]
check("at most three requests waiting from one address", codes == [200, 200, 200, 429], codes)

# ---- playing an address
music = MUSIC


class Quiet(http.server.SimpleHTTPRequestHandler):
    def __init__(self, *a, **k):
        super().__init__(*a, directory=music, **k)

    def log_message(self, *a):
        pass


srv = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Quiet)
threading.Thread(target=srv.serve_forever, daemon=True).start()
url = f"http://127.0.0.1:{srv.server_address[1]}/radio.mp3"
z1, z2 = o1["zone_id"], o2["zone_id"]
z1 = next(z["id"] for z in req("/api/zones", cookie=admin)[1] if z["home"] == o1["id"])
code, body, _ = req(f"/api/zones/{z1}/url", "POST", {"url": url}, cookie=admin)
check("play an address", code == 200 and body == {"queued": 1}, body)
playing = wait(lambda: (lambda z: z["state"] == "playing" and z["now_playing"]["source"] == "url" and z)(req(f"/api/zones/{z1}", cookie=admin)[1]))
check("…it plays, named after the file", bool(playing) and playing["now_playing"]["title"] == "radio.mp3", playing and playing["now_playing"])
req(f"/api/zones/{z1}/url", "POST", {"url": url, "title": "Doorbell", "mode": "append"}, cookie=admin)
titles = lambda: [i["title"] for i in req(f"/api/zones/{z1}", cookie=admin)[1]["queue"]]
check("…or adds it to the queue, with a title", wait(lambda: titles() == ["radio.mp3", "Doorbell"]), titles())
check("only http(s) addresses", req(f"/api/zones/{z1}/url", "POST", {"url": "file:///etc/passwd"}, cookie=admin)[0] == 400)

# ---- save and restore
albums = req("/api/albums", cookie=admin)[1]
alb = next(a for a in albums if a["title"] == "Long Tones")
req(f"/api/zones/{z1}/queue", "POST", {"album_id": alb["id"], "mode": "replace", "start": 1}, cookie=admin)
req(f"/api/zones/{z1}/control", "POST", {"action": "shuffle", "enabled": False}, cookie=admin)
req(f"/api/outputs/{o1['id']}/volume", "POST", {"volume": 30}, cookie=admin)
wait(lambda: req(f"/api/zones/{z1}", cookie=admin)[1]["state"] == "playing")
time.sleep(1.5)
code, body, _ = req(f"/api/zones/{z1}/snapshot", "POST", cookie=admin)
check("save a zone's state", code == 200 and body["saved"] == o1["id"] and body["items"] == len(req(f"/api/albums/{alb['id']}", cookie=admin)[1]["tracks"]), body)
req(f"/api/zones/{z1}/url", "POST", {"url": url, "title": "Announcement"}, cookie=admin)
req(f"/api/outputs/{o1['id']}/volume", "POST", {"volume": 60}, cookie=admin)
req(f"/api/zones/{z1}/control", "POST", {"action": "shuffle", "enabled": True}, cookie=admin)
check("…something else plays meanwhile", wait(lambda: req(f"/api/zones/{z1}", cookie=admin)[1]["now_playing"]["title"] == "Announcement"))
code, _, _ = req(f"/api/zones/{z1}/restore", "POST", cookie=admin)
back = lambda: (lambda z: z["now_playing"]["album_id"] == alb["id"] and z["index"] == 1 and z)(req(f"/api/zones/{z1}", cookie=admin)[1])
z = wait(back)
check("restored: the album, at the same track", code == 204 and bool(z), z and (z["index"], z["now_playing"]["title"]))
check("…playing again, at about the same place", bool(z) and z["state"] == "playing" and z["position_ms"] >= 1000, z and z["position_ms"])
check("…shuffle as it was", bool(z) and z["shuffle"] is False)
check("…the speaker's volume as it was", next(o for o in req("/api/outputs", cookie=admin)[1] if o["id"] == o1["id"])["volume"] == 30)
check("nothing saved: nothing to restore", req(f"/api/zones/{next(z['id'] for z in req('/api/zones', cookie=admin)[1] if z['home'] == o2['id'])}/restore", "POST", cookie=admin)[0] == 404)
req(f"/api/zones/{z1}/control", "POST", {"action": "stop"}, cookie=admin)
srv.shutdown()

print(json.dumps({"ok": ok, "failures": fail}, separators=(",", ":")))
