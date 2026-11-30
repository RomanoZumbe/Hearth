"""Multi-user phase 2: what each role may do. argv: repo root.

1. Every route of the API (read from src/api.rs) as a user, a listener, a guest and a device:
   write routes are refused (403) exactly when the role lacks the ability the plan gives the
   route (the table below is the specification), and never otherwise; reads are open. Requests
   that are let through use made-up ids, so they fail harmlessly (404/400); nothing an admin
   alone may do is ever run.
2. The playback rules on a silent output: playing in an idle zone, replacing what plays (admins
   only), adding, pausing, skipping, clearing, reordering, per role.
3. Admins change the matrix; /api/me says what one may do; only admins see the matrix.
"""
import json, os, re, sys, time, urllib.error, urllib.request

B = os.environ.get("HEARTH_URL", "http://127.0.0.1:9350")
ROOT = sys.argv[1]
ok = fail = 0


def check(name, cond, info=""):
    global ok, fail
    if cond:
        ok += 1
        print("PASS", name)
    else:
        fail += 1
        print("FAIL", name, info)


def req(path, method="GET", body=None, cookie=None, bearer=None):
    h = {"content-type": "application/json"}
    if cookie:
        h["cookie"] = cookie
    if bearer:
        h["authorization"] = f"Bearer {bearer}"
    data = json.dumps(body).encode() if body is not None else (b"{}" if method != "GET" else None)
    r = urllib.request.Request(B + path, data=data, method=method, headers=h)
    try:
        res = urllib.request.urlopen(r, timeout=8)
        t = res.read()
        try:
            return res.status, json.loads(t) if t else None
        except Exception:
            return res.status, None
    except urllib.error.HTTPError as e:
        t = e.read()
        try:
            return e.code, json.loads(t)
        except Exception:
            return e.code, None
    except TimeoutError:
        return "timeout", None


def session(name, password):
    r = urllib.request.Request(B + "/api/login", data=json.dumps({"name": name, "password": password}).encode(), method="POST", headers={"content-type": "application/json"})
    res = urllib.request.urlopen(r, timeout=20)
    c = res.headers.get("set-cookie", "")
    return c.split(";")[0]


# ---- people
r = urllib.request.Request(B + "/api/setup", data=json.dumps({"name": "Admin", "password": "admin-pass-1"}).encode(), method="POST", headers={"content-type": "application/json"})
admin = urllib.request.urlopen(r, timeout=20).headers.get("set-cookie", "").split(";")[0]
req("/api/users", "POST", {"name": "Uma", "role": "user", "password": "uma-pass-1"}, cookie=admin)
req("/api/users", "POST", {"name": "Leo", "role": "listener", "password": "leo-pass-1"}, cookie=admin)
user, listener = session("Uma", "uma-pass-1"), session("Leo", "leo-pass-1")
dev = req("/api/devices", "POST", {"label": "Kitchen Pi"}, cookie=admin)[1]["token"]
ROLES = {"user": {"cookie": user}, "listener": {"cookie": listener}, "guest": {}, "device": {"bearer": dev}}

# ---- the specification: the ability each write route needs (the plan's role table)
CAN = {
    "user": {"play", "add", "reorder", "pause", "control", "zones", "playlists", "favorites", "library", "alarms", "appearance", "record", "own_eq"},
    "listener": {"play", "add", "pause", "favorites"},
}
CAN["guest"], CAN["device"] = CAN["listener"], CAN["user"]


def need(method, path):
    """None: open (reads); 'dynamic': its handler decides (tested below); else the ability."""
    if path in ("/api/login", "/api/logout", "/api/setup", "/api/status", "/api/settings/access", "/api/permissions", "/api/zone-limits", "/api/eq/assignments") or path == "/api/me" or path.startswith(("/api/changelog", "/api/me/", "/api/users", "/api/devices", "/api/links", "/api/linked", "/api/homeassistant")):
        return "dynamic"
    if method == "GET":
        return None
    if path in ("/api/zones/{id}/queue", "/api/zones/{id}/radio", "/api/zones/{id}/input", "/api/zones/{id}/play_service", "/api/zones/{id}/control", "/api/zones/{id}/url", "/api/zones/{id}/restore",
                "/api/zones/{id}/queue/item/{uid}", "/api/zones/{id}/queue/move_item", "/api/zones/{id}/listen") or path.startswith(("/api/playlists", "/api/zones/{id}/party")):
        return "dynamic"  # (phase 3: owners, collaboration and "added by" decide; tests/api/collab.py)
    table = [
        (("/api/zones/{id}/queue/{index}", "/api/zones/{id}/queue/move"), "reorder"),
        (("/api/zones/{id}/sleep", "/api/outputs/{id}/volume", "/api/zones/{id}/announce"), "control"),
        (("/api/zones/{id}/snapshot",), "pause"),
        (("/api/zones/{id}/group", "/api/zones/{id}/ungroup", "/api/zones/{id}/split", "/api/zones/{id}/transfer"), "zones"),
        (("/api/media", "/api/media/{id}", "/api/inputs/{id}/media", "/api/inputs/{id}/medium"), "library"),
        (("/api/artists/{id}/image", "/api/albums/{id}/cover", "/api/albums/{id}/cover/pick", "/api/albums/{id}/meta"), "metadata"),
    ]
    for paths, cap in table:
        if path in paths:
            return cap
    for prefix, cap in [("/api/favorites", "favorites"), ("/api/library/linked", "library"), ("/api/radio/stations", "library"),
                        ("/api/alarms", "alarms"), ("/api/appearance", "appearance"), ("/api/themes", "appearance"), ("/api/waves", "appearance"),
                        ("/api/tags", "metadata"), ("/api/tracks/", "metadata"), ("/api/plays", "history"), ("/api/history", "history")]:
        if path.startswith(prefix):
            return cap
    return "settings"


# ---- every route, from the source
src = open(os.path.join(ROOT, "src/api.rs")).read()
routes = []
for m in re.finditer(r'\.route\("([^"]+)",\s*(.+?)\)\n', src):
    path, handlers = m.group(1), m.group(2)
    if not path.startswith("/api/"):
        continue
    for meth in re.findall(r"\b(get|post|put|patch|delete)\(", handlers):
        routes.append((meth.upper(), path))
check("the route list was read from the source", len(routes) > 150, len(routes))
fill = lambda p: re.sub(r"\{[^}]+\}", "999999", p)
wrong = []
tried = 0
for method, path in routes:
    n = need(method, path)
    # reads are open by design (and some go online); the sweep is about what writes
    if n == "dynamic" or n is None:
        continue
    for role, auth in ROLES.items():
        allowed = n is None or n in CAN[role]
        code, body = req(fill(path), method, None, **auth)
        tried += 1
        # the permission check's refusals say what was needed; a handler's own 403 (a bundled
        # theme can't be deleted) is something else
        refused = code == 403 and isinstance(body, dict) and "need" in body
        if allowed and (refused or code == 401):
            wrong.append(f"{role} {method} {path}: {code} (should be let through)")
        if not allowed and not (refused and body["need"] == n):
            wrong.append(f"{role} {method} {path}: {code} {body and body.get('need')} (should be refused for {n})")
check(f"every write route as every role: refused exactly where the role lacks the ability ({tried} requests)", not wrong, wrong[:12])
check("reads are open to every role", all(req(p, **auth)[0] == 200 for p in ("/api/albums", "/api/zones", "/api/playlists", "/api/tags") for auth in ROLES.values()))
code, body = req(fill("/api/albums/{id}/cover"), "PUT", None, cookie=user)
check("a refusal says what the role may not do", code == 403 and "your role may not edit metadata" in body["error"] and body["need"] == "metadata", body)
# Home Assistant's address and token: even reading them needs the Settings ability
check("Home Assistant settings: admins only, reading too", req("/api/homeassistant", cookie=user)[0] == 403 and req("/api/homeassistant", "PUT", {"url": "http://x:8123"}, cookie=user)[0] == 403 and req("/api/homeassistant", cookie=admin)[0] == 200)

# ---- playback rules (a silent virtual output)
zid = next(o["zone_id"] for o in req("/api/outputs", cookie=admin)[1] if o["kind"] == "null")
albums = req("/api/albums", cookie=admin)[1]
long = next(a for a in albums if a["title"] == "Long Tones")
other = next(a for a in albums if a["title"] != "Long Tones")
z = lambda: req(f"/api/zones/{zid}", cookie=admin)[1]
q = lambda role, body: req(f"/api/zones/{zid}/queue", "POST", body, **ROLES[role])[0]
ctl = lambda role, action, **kw: req(f"/api/zones/{zid}/control", "POST", {"action": action, **kw}, **ROLES[role])[0]


def wait(fn, t=8):
    end = time.time() + t
    while time.time() < end:
        if fn():
            return True
        time.sleep(0.2)
    return False


check("a listener may play in an idle zone", q("listener", {"album_id": long["id"], "mode": "replace"}) == 200 and wait(lambda: z()["state"] == "playing"))
code = q("listener", {"album_id": other["id"], "mode": "replace"})
check("…but not replace what plays", code == 403 and z()["queue"][0]["album"] == "Long Tones", code)
check("…nor may a user", q("user", {"album_id": other["id"], "mode": "replace"}) == 403 and q("device", {"album_id": other["id"], "mode": "replace"}) == 403)
n0 = len(z()["queue"])
check("everyone may add (at the end or next)", q("listener", {"album_id": other["id"], "mode": "append"}) == 200 and q("guest", {"album_id": other["id"], "mode": "next"}) == 200 and wait(lambda: len(z()["queue"]) > n0))
check("radio and inputs count as replacing too", req(f"/api/zones/{zid}/radio", "POST", {"uuid": "x", "name": "X", "url": "http://127.0.0.1:9/x"}, cookie=listener)[0] == 403)
check("a listener may pause and resume", ctl("listener", "pause") == 204 and wait(lambda: z()["state"] == "paused") and ctl("guest", "play") == 204 and wait(lambda: z()["state"] == "playing"))
check("…but not skip, seek or change the volume", ctl("listener", "next") == 403 and ctl("guest", "seek", position_ms=1000) == 403 and ctl("listener", "volume", volume=10) == 403)
check("…nor reorder, remove or clear", req(f"/api/zones/{zid}/queue/move", "POST", {"from": 1, "to": 2}, cookie=listener)[0] == 403
      and req(f"/api/zones/{zid}/queue/1", "DELETE", cookie=listener)[0] == 403 and req(f"/api/zones/{zid}/queue", "DELETE", cookie=listener)[0] == 403)
check("a user may skip and reorder", ctl("user", "jump", index=0) == 204 and req(f"/api/zones/{zid}/queue/move", "POST", {"from": 1, "to": 2}, cookie=user)[0] == 204)
check("…but not clear what plays", req(f"/api/zones/{zid}/queue", "DELETE", cookie=user)[0] == 403)
check("an admin replaces what plays", req(f"/api/zones/{zid}/queue", "POST", {"album_id": other["id"], "mode": "replace"}, cookie=admin)[0] == 200 and wait(lambda: z()["queue"][0]["album"] == other["title"]))
ctl("user", "stop")
wait(lambda: z()["state"] == "stopped")
check("a stopped queue: a user may clear it (tidying, not replacing)", req(f"/api/zones/{zid}/queue", "DELETE", cookie=user)[0] == 204)

# ---- the matrix
check("only admins see the matrix", req("/api/permissions", cookie=user)[0] == 403 and req("/api/permissions")[0] == 403)
code, m = req("/api/permissions", cookie=admin)
check("admins see it, with the abilities' names and the defaults", code == 200 and len(m["caps"]) == 18 and set(m["matrix"]["listener"]) == CAN["listener"] and m["defaults"] == m["matrix"], m)
me = lambda auth: req("/api/me", **auth)[1]["can"]
check("/api/me says what one may do", set(me(ROLES["listener"])) == CAN["listener"] and set(me(ROLES["user"])) == CAN["user"] and "users" in me({"cookie": admin}), me(ROLES["listener"]))
new = {"user": sorted(CAN["user"]), "listener": sorted(CAN["listener"] | {"control"})}
check("an admin gives listeners skipping", req("/api/permissions", "PUT", new, cookie=admin)[0] == 200 and "control" in me(ROLES["guest"]))
req(f"/api/zones/{zid}/queue", "POST", {"album_id": long["id"], "mode": "replace"}, cookie=admin)
wait(lambda: z()["state"] == "playing")
check("…and then they may", ctl("listener", "next") == 204)
check("people and devices stay with admins", req("/api/permissions", "PUT", {"user": ["users"], "listener": []}, cookie=admin)[0] == 200 and "users" not in me(ROLES["user"])
      and req("/api/users", cookie=user)[0] == 403)
req("/api/permissions", "PUT", m["defaults"], cookie=admin)
ctl("user", "stop")
check("the defaults again", set(me(ROLES["listener"])) == CAN["listener"])

print(json.dumps({"ok": ok, "fail": fail}))
