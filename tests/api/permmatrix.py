"""Permissions matrix (finalization plan, phase 3): every route of the server, read from every
module's source (not only src/api.rs), called as every kind of caller, compared with the
permission table of docs/users.md. argv: repo root.

Callers: an admin, a user, a listener, a guest (no login, home network), a device token, and
nobody (no login with guests switched off). Each answer is classified as let through (any
answer but 401/403) or refused (401/403), and compared with the expectation:

- **Nobody** gets 401 everywhere under /api/ except the few routes a client needs before it has
  a login (status, login, setup, linking, Spotify's return, the Spotify player pages). Files
  outside /api/ (streams, plugin web files, downloads for bridges and the app) are open.
- **Reads** are open to everyone let in, except what docs/users.md and docs/api.md keep for
  admins (people, devices, access, the matrix, zone limits, Home Assistant, the setup, music
  folders, updates, plugins, USB serial, the change log, linked apps) or for an ability
  (Review: import; suggestions: metadata).
- **Writes** need the ability the table gives them (the abilities per role are the table's
  defaults); writes outside the table need admin. Routes whose handler decides (playing versus
  replacing, owners of playlists and queue items, one's own account) have their outcome per
  role written out below.

Requests use made-up ids and empty bodies, so what is let through fails harmlessly (404, 400,
422); nothing an admin alone may do is ever run by someone else. Some answers are "limited"
(let through, showing less): a few of those are checked at the end (plays, activity, the
account).
"""
import json, os, re, sys, urllib.error, urllib.request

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
        print("FAIL", name, str(info)[:3000])


def req(path, method="GET", body=None, cookie=None, bearer=None, raw=False):
    h = {"content-type": "application/json"}
    if cookie:
        h["cookie"] = cookie
    if bearer:
        h["authorization"] = f"Bearer {bearer}"
    data = json.dumps(body).encode() if body is not None else (b"{}" if method not in ("GET", "HEAD") else None)
    r = urllib.request.Request(B + path, data=data, method=method, headers=h)
    try:
        res = urllib.request.urlopen(r, timeout=10)
        t = res.read(65536)
        if raw:
            return res.status, t
        try:
            return res.status, json.loads(t) if t else None
        except Exception:
            return res.status, None
    except urllib.error.HTTPError as e:
        t = e.read(65536)
        try:
            return e.code, json.loads(t)
        except Exception:
            return e.code, None
    except Exception as e:  # a timeout, a closed connection
        return f"error {e}", None


def post_login(name, password):
    r = urllib.request.Request(B + "/api/login", data=json.dumps({"name": name, "password": password}).encode(), method="POST", headers={"content-type": "application/json"})
    return urllib.request.urlopen(r, timeout=20).headers.get("set-cookie", "").split(";")[0]


# ---------- every route, from every module
TEST_ONLY = re.compile(r"^/api/test/|^/api/serial/test/|^/api/drafts/test$|/test-message$")
routes = []
for d, _, files in os.walk(os.path.join(ROOT, "src")):
    for f in sorted(files):
        if not f.endswith(".rs"):
            continue
        text = open(os.path.join(d, f), encoding="utf-8").read()
        for m in re.finditer(r'\.route\(\s*"([^"]+)",', text):
            path = m.group(1)
            i, depth = m.end(), 1
            while depth and i < len(text):
                depth += {"(": 1, ")": -1}.get(text[i], 0)
                i += 1
            ctx = text[text.rfind("\n", 0, text.rfind("\n", 0, m.start()) - 1):i]
            if TEST_ONLY.search(path) or "HEARTH_TEST_" in ctx:
                continue
            for meth in sorted({h.upper() for h in re.findall(r"\b(get|post|put|patch|delete|any)\(", text[m.end():i])}):
                routes.append((meth if meth != "ANY" else "POST", path))
routes = sorted(set(routes), key=lambda r: (r[1], r[0]))
check("every route was read from the source (all modules)", len(routes) > 240, len(routes))

# ---------- the callers
r = urllib.request.Request(B + "/api/setup", data=json.dumps({"name": "Admin", "password": "admin-pass-1"}).encode(), method="POST", headers={"content-type": "application/json"})
admin = urllib.request.urlopen(r, timeout=20).headers.get("set-cookie", "").split(";")[0]
req("/api/users", "POST", {"name": "Uma", "role": "user", "password": "uma-pass-1"}, cookie=admin)
req("/api/users", "POST", {"name": "Leo", "role": "listener", "password": "leo-pass-1"}, cookie=admin)
user, listener = post_login("Uma", "uma-pass-1"), post_login("Leo", "leo-pass-1")
dev = req("/api/devices", "POST", {"label": "Kitchen Pi"}, cookie=admin)[1]["token"]
links = next((p for p in req("/api/plugins", cookie=admin)[1]["plugins"] if p["id"] == "links"), None)
if links:
    req("/api/plugins/links", "PUT", {"approve": [x["id"] if isinstance(x, dict) else x for x in links.get("permissions", [])], "enabled": True}, cookie=admin)
check("the example Links plugin is on (for the plugin routes)", any(p["id"] == "links" and p["enabled"] for p in req("/api/plugins", cookie=admin)[1]["plugins"]))
CALLERS = {"admin": {"cookie": admin}, "user": {"cookie": user}, "listener": {"cookie": listener}, "guest": {}, "device": {"bearer": dev}}

# ---------- the specification
CAN = {
    "admin": {"play", "replace", "add", "reorder", "pause", "control", "zones", "playlists", "favorites", "library", "alarms", "appearance",
              "metadata", "history", "record", "import", "settings", "own_eq", "users"},
    "user": {"play", "add", "reorder", "pause", "control", "zones", "playlists", "favorites", "library", "alarms", "appearance", "record", "own_eq"},
    "listener": {"play", "add", "pause", "favorites"},
}
CAN["guest"], CAN["device"] = CAN["listener"], CAN["user"]
EVERYONE = {"admin", "user", "listener", "guest", "device"}
PEOPLE = {"admin", "user", "listener"}  # logged-in people (not guests, not devices)

# Reachable without any login (guests off, no cookie, no token).
OPEN_NOBODY = {("GET", "/api/status"), ("POST", "/api/login"), ("GET", "/api/login/sso"), ("POST", "/api/logout"), ("GET", "/api/me"), ("POST", "/api/setup"),
               ("GET", "/api/spotify/callback"), ("GET", "/api/spotify/devices/{id}/socket"), ("POST", "/api/links"), ("GET", "/api/links/{id}")}

# Reads only some may make: {path prefix or path: who}.
ADMIN = {"admin"}
READS = {
    "/api/users": ADMIN, "/api/users/{id}/sessions": ADMIN, "/api/devices": ADMIN, "/api/settings/access": ADMIN, "/api/permissions": ADMIN,
    "/api/zone-limits": ADMIN, "/api/homeassistant": ADMIN, "/api/library/folders": ADMIN, "/api/library/browse": ADMIN,
    "/api/updates": ADMIN, "/api/serial": ADMIN, "/api/plugins": ADMIN, "/api/changelog": ADMIN, "/api/links": ADMIN,
    # Spotify's Check access tries saving and following on the account
    "/api/spotify/check": ADMIN,
    # Review (recordings may be private): the import ability
    "/api/drafts": {r for r in EVERYONE if "import" in CAN[r]},
    # suggestions: reading and deciding need the metadata ability
    "/api/suggestions": {r for r in EVERYONE if "metadata" in CAN[r]},
    # your own account: people and devices with a login (a guest has none)
    "/api/me/sessions": PEOPLE,
    # a track's original file for the phone's own player: people only (offline)
    "/api/tracks/{id}/file": PEOPLE,
    # a plugin's values: those the plugin is for (Links: admins and users, its default), and
    # one's own values need a person
    "/api/plugins/{id}/storage": {"admin", "user"},
}
# anyone's picture; a linking app polls; the plugins this person's app loads
READ_OPEN_EXCEPTIONS = {"/api/users/{id}/avatar", "/api/links/{id}", "/api/plugins/active"}


def read_need(path):
    if path in READ_OPEN_EXCEPTIONS:
        return EVERYONE
    for k, who in sorted(READS.items(), key=lambda kv: -len(kv[0])):
        if path == k or path.startswith(k + "/"):
            return who
    return EVERYONE


def ability(method, path):
    """The table's ability for a write route, or None when the handler decides (DYNAMIC)."""
    table = [
        (("/api/zones/{id}/queue/{index}", "/api/zones/{id}/queue/move"), "reorder"),
        (("/api/zones/{id}/sleep", "/api/outputs/{id}/volume", "/api/zones/{id}/announce"), "control"),
        (("/api/zones/{id}/snapshot",), "pause"),
        (("/api/zones/{id}/group", "/api/zones/{id}/ungroup", "/api/zones/{id}/split", "/api/zones/{id}/transfer"), "zones"),
        (("/api/media", "/api/media/{id}", "/api/inputs/{id}/media", "/api/inputs/{id}/medium"), "library"),
        (("/api/artists/{id}/image", "/api/albums/{id}/cover", "/api/albums/{id}/cover/pick", "/api/albums/{id}/meta"), "metadata"),
        (("/api/inputs/{id}/record",), "record"),
    ]
    for paths, cap in table:
        if path in paths:
            return cap
    for prefix, cap in [("/api/drafts", "import"), ("/api/rips/", "import"), ("/api/favorites", "favorites"), ("/api/library/linked", "library"),
                        ("/api/radio/stations", "library"), ("/api/alarms", "alarms"), ("/api/appearance", "appearance"), ("/api/themes", "appearance"),
                        ("/api/waves", "appearance"), ("/api/tags", "metadata"), ("/api/tracks/", "metadata"), ("/api/plays", "history"), ("/api/history", "history")]:
        if path.startswith(prefix):
            return cap
    return "settings"


# Writes whose handler decides: who is let through with a made-up id and an empty body. (What
# they may then really do is covered by the suites named.)
LOGGED_IN = EVERYONE - {"guest"}
DYNAMIC = {
    # playback: playing versus replacing versus adding is decided on the body (permissions, collab)
    ("POST", "/api/zones/{id}/queue"): EVERYONE,
    ("POST", "/api/zones/{id}/radio"): EVERYONE, ("POST", "/api/zones/{id}/input"): EVERYONE, ("POST", "/api/zones/{id}/play_service"): EVERYONE,
    ("POST", "/api/zones/{id}/control"): EVERYONE, ("POST", "/api/zones/{id}/url"): EVERYONE, ("POST", "/api/zones/{id}/restore"): EVERYONE,
    # clearing: those who may reorder (a stopped queue) or replace (permissions)
    ("DELETE", "/api/zones/{id}/queue"): {r for r in EVERYONE if "reorder" in CAN[r]},
    ("DELETE", "/api/zones/{id}/queue/item/{uid}"): EVERYONE, ("POST", "/api/zones/{id}/queue/move_item"): EVERYONE,
    # shared listening: people only (guests can't join) (sessions)
    ("POST", "/api/zones/{id}/listen"): PEOPLE, ("DELETE", "/api/zones/{id}/listen"): PEOPLE,
    # party mode: settings for those who may replace, requests and votes by anyone (party)
    ("PUT", "/api/zones/{id}/party"): EVERYONE, ("DELETE", "/api/zones/{id}/party/requests/{rid}"): EVERYONE,
    ("POST", "/api/zones/{id}/party/requests/{rid}/vote"): EVERYONE, ("POST", "/api/zones/{id}/party/requests/{rid}/approve"): EVERYONE,
    # playlists: owners, visibility, collaboration (collab)
    **{(m, p): EVERYONE for m, p in [("POST", "/api/playlists"), ("PATCH", "/api/playlists/{id}"), ("DELETE", "/api/playlists/{id}"),
                                     ("POST", "/api/playlists/{id}/tracks"), ("DELETE", "/api/playlists/{id}/tracks/{index}"),
                                     ("POST", "/api/playlists/{id}/move"), ("DELETE", "/api/playlists/{id}/entries/{uid}"),
                                     ("POST", "/api/playlists/{id}/move_entry")]},
    # your own account (users)
    ("PATCH", "/api/me"): PEOPLE, ("DELETE", "/api/me/sessions/{id}"): PEOPLE, ("POST", "/api/me/tokens"): PEOPLE,
    ("POST", "/api/me/device"): PEOPLE, ("PUT", "/api/me/prefs"): PEOPLE, ("PUT", "/api/me/avatar"): PEOPLE, ("DELETE", "/api/me/avatar"): PEOPLE,
    # the phone's own player: what it keeps offline, what it played (offline)
    ("POST", "/api/offline/resolve"): PEOPLE, ("POST", "/api/me/plays"): PEOPLE,
    # people, devices, access, the matrix, zone limits, the change log: admins (users, changelog)
    **{(m, p): ADMIN for m, p in [("POST", "/api/users"), ("PATCH", "/api/users/{id}"), ("DELETE", "/api/users/{id}"), ("DELETE", "/api/users/{id}/sessions"),
                                  ("PUT", "/api/users/{id}/avatar"), ("DELETE", "/api/users/{id}/avatar"), ("POST", "/api/devices"), ("DELETE", "/api/devices/{id}"),
                                  ("PUT", "/api/settings/access"), ("PUT", "/api/permissions"), ("PUT", "/api/zone-limits"), ("PUT", "/api/changelog/settings"),
                                  ("POST", "/api/changelog/{id}/undo"), ("POST", "/api/links/{id}/approve"), ("DELETE", "/api/links/{id}"), ("DELETE", "/api/linked/{id}"),
                                  ("PUT", "/api/homeassistant"), ("POST", "/api/homeassistant/test"), ("PUT", "/api/homeassistant/outputs"),
                                  ("POST", "/api/setup/done"), ("PUT", "/api/setup/name"), ("PUT", "/api/library/folders"), ("DELETE", "/api/library/folders"),
                                  ("PUT", "/api/updates"), ("POST", "/api/updates/check"), ("POST", "/api/plugins"), ("PUT", "/api/plugins/{id}"), ("DELETE", "/api/plugins/{id}")]},
    # your own EQ for albums and tracks, or the household's (eqown, eqassign): the handler checks own_eq / settings
    # (a device is nobody's: it has no "own", so it needs the settings ability like the household's EQ)
    ("PUT", "/api/eq/assignments"): {r for r in PEOPLE if "own_eq" in CAN[r]}, ("DELETE", "/api/eq/assignments"): {r for r in PEOPLE if "own_eq" in CAN[r]},
    # suggestions: anyone logged in files one; deciding needs metadata (suggestions)
    ("POST", "/api/suggestions"): LOGGED_IN, ("POST", "/api/suggestions/{id}/accept"): {r for r in EVERYONE if "metadata" in CAN[r]},
    ("POST", "/api/suggestions/{id}/reject"): {r for r in EVERYONE if "metadata" in CAN[r]},
    # plugins' rows on For you: playing them as the caller (mixes)
    ("POST", "/api/foryou/plugins/{id}/{item}/play"): EVERYONE,
    # a plugin's storage and routes: the plugin's own rules (an unknown plugin: 404 for all)
    ("PUT", "/api/plugins/{id}/storage/{scope}/{key}"): {"admin", "user"}, ("DELETE", "/api/plugins/{id}/storage/{scope}/{key}"): {"admin", "user"},
    ("POST", "/api/plugins/{id}/r"): EVERYONE, ("POST", "/api/plugins/{id}/r/{*rest}"): EVERYONE,
    # logging in and out, the first admin: anyone (after the setup, /api/setup refuses everyone: 409)
    ("POST", "/api/login"): EVERYONE, ("POST", "/api/logout"): EVERYONE, ("POST", "/api/setup"): EVERYONE,
    # linked apps ask without a login
    ("POST", "/api/links"): EVERYONE,
}


def expect(method, path, caller):
    """The callers let through: a set."""
    if not path.startswith("/api/"):
        return EVERYONE | {"nobody"}
    open_nobody = {"nobody"} if (method, path) in OPEN_NOBODY else set()
    if method == "GET":
        return read_need(path) | open_nobody
    if (method, path) in DYNAMIC:
        return DYNAMIC[(method, path)] | open_nobody
    cap = ability(method, path)
    return {r for r in EVERYONE if cap in CAN[r]} | open_nobody


def fill(p):
    """Made-up ids, except the plugin: the example Links plugin (switched on above)."""
    p = p.replace("/api/plugins/{id}/", "/api/plugins/links/").replace("/api/foryou/plugins/{id}/", "/api/foryou/plugins/links/")
    p = p.replace("{scope}", "user")
    return re.sub(r"\{\*?[^}]+\}", "999999", p)
# requests that would end the caller's session or change who may log in: run with throwaway logins
LAST = {("POST", "/api/logout")}
# GETs that stream or wait: just the status line
SLOW = {"/api/ws", "/api/spotify/devices/{id}/socket", "/stream/{file}"}


# Bodies for routes whose body is read before the handler checks who asks (otherwise the 422 for
# an empty body would hide the refusal). Harmless when run: made-up ids, values as they were.
BODIES = {
    ("PUT", "/api/changelog/settings"): {"days": 365}, ("POST", "/api/devices"): {"label": "matrix"},
    ("PUT", "/api/homeassistant/outputs"): {"entity_ids": []}, ("DELETE", "/api/library/folders"): {"path": "/nonexistent-999999"},
    ("PUT", "/api/library/folders"): {"path": "/nonexistent-999999"}, ("PUT", "/api/setup/name"): {"name": "Hearth"},
    ("PUT", "/api/eq/assignments"): {"output_id": "999999", "album_id": 999999}, ("DELETE", "/api/eq/assignments"): {"output_id": "999999", "album_id": 999999},
    ("POST", "/api/users"): {"name": "Matrix", "role": "listener", "password": "matrix-pass-1"}, ("PUT", "/api/settings/access"): {"guests": True},
    ("PUT", "/api/zone-limits"): {"rules": []}, ("POST", "/api/me/tokens"): {"label": "matrix"}, ("POST", "/api/me/device"): {"label": "matrix"},
    ("POST", "/api/offline/resolve"): {}, ("POST", "/api/me/plays"): {"plays": []},
    ("PUT", "/api/permissions"): {"user": sorted(CAN["user"] - {"users"}), "listener": sorted(CAN["listener"])},
    ("POST", "/api/suggestions"): {"kind": "track", "target": {"id": 999999}, "changes": {"title": "x"}},
    ("POST", "/api/media"): {"name": "Matrix tape", "icon": "cassette"}, ("PUT", "/api/updates"): {"enabled": False},
}
# Handlers' own 403s that are about the thing, not the caller (everyone gets them).
NOT_ABOUT_CALLER = ("turned off", "bundled themes can't be changed")


def outcome(code, body=None):
    # a feature switched off in hearth.toml, a bundled theme: 403 for everyone, not a refusal of the caller
    if code == 403 and isinstance(body, dict) and any(x in str(body.get("error", "")) for x in NOT_ABOUT_CALLER):
        return "through"
    # an online service that doesn't answer (pointed at a closed port here): the server's 502
    if code == 502:
        return "through"
    return "refused" if code in (401, 403) else ("error" if not isinstance(code, int) or code >= 500 else "through")


wrong, grid = [], {}
for method, path in routes:
    if (method, path) in LAST or path in SLOW:
        continue
    for caller, auth in CALLERS.items():
        code, body = req(fill(path), method, BODIES.get((method, path)), **auth)
        o = outcome(code, body)
        grid[(method, path, caller)] = code
        want = caller in expect(method, path, caller)
        if o == "error":
            wrong.append(f"{caller} {method} {path}: {code} (a server error)")
        elif want and o == "refused":
            wrong.append(f"{caller} {method} {path}: {code} {body and body.get('error')} (should be let through)")
        elif not want and o != "refused":
            wrong.append(f"{caller} {method} {path}: {code} (should be refused)")
check(f"every route as admin, user, listener, guest and device: as the table says ({len(grid)} requests)", not wrong, "\n".join(wrong))
# an online directory that doesn't answer is its failure: 502, not the caller's 400
code, body = req("/api/radio/search?q=jazz", cookie=admin)
check("Radio Browser unreachable: 502 (like MusicBrainz)", code == 502 and "Radio Browser" in str(body), (code, body))

# ---- nobody: guests off, no login
req("/api/settings/access", "PUT", {"guests": False}, cookie=admin)
check("guests switched off", req("/api/settings/access", cookie=admin)[1].get("guests") is False)
wrong = []
for method, path in routes:
    if (method, path) in LAST or path in SLOW:
        continue
    code, body = req(fill(path), method, BODIES.get((method, path)))
    o = outcome(code, body)
    want = "nobody" in expect(method, path, "nobody")
    if o == "error":
        wrong.append(f"nobody {method} {path}: {code} (a server error)")
    elif want and o == "refused":
        wrong.append(f"nobody {method} {path}: {code} (should be open before logging in)")
    elif not want and code != 401 and not (path == "/api/me" and code == 403):  # /api/me is open; changing it refuses with 403
        wrong.append(f"nobody {method} {path}: {code} (should be 401)")
check("without a login (guests off): 401 everywhere but the few routes a client needs first", not wrong, "\n".join(wrong))
code, st = req("/api/status", bearer="not-a-token")
check("a wrong token: only what a client needs to log in", code == 200 and st.get("authorized") is False and st.get("library") is None, st)
check("…and nothing else", req("/api/albums", bearer="not-a-token")[0] == 401 and req("/api/zones", cookie="hearth_session=forged")[0] == 401)
req("/api/settings/access", "PUT", {"guests": True}, cookie=admin)

# ---- logging out ends only that login
throw = post_login("Uma", "uma-pass-1")
check("logging out ends that login only", req("/api/logout", "POST", cookie=throw)[0] in (200, 204) and req("/api/me", cookie=throw)[1]["who"]["kind"] != "user"
      and req("/api/me", cookie=user)[1]["who"]["kind"] == "user")

# ---- limited answers: let through, showing less
check("a guest's /api/me: a listener without an account, no abilities beyond the listener's", set(req("/api/me")[1]["can"]) == CAN["guest"] - {"users"} and req("/api/me")[1]["who"]["kind"] == "guest")
check("a device acts as a user, never as an admin", set(req("/api/me", bearer=dev)[1]["can"]) == CAN["user"] and req("/api/me", bearer=dev)[1]["admin"] is False)
code, plays_user = req("/api/plays", cookie=user)
check("plays: let through for a user, limited to their own", code == 200 and all(p.get("user_id") in (None, req("/api/me", cookie=user)[1]["who"]["user"]["id"]) for p in (plays_user.get("plays", plays_user) if isinstance(plays_user, dict) else plays_user or [])), plays_user)
print(json.dumps({"ok": ok, "fail": fail}))
