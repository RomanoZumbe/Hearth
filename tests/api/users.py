"""Multi-user phase 1: accounts and login. argv: mode, repo root.

- "main": an open server gets its first admin; guests (this machine is on the home network),
  people with passwords and PINs, roles for managing people, sessions, API and device tokens,
  password changes, disabling, the last admin, slowed-down and limited wrong logins, nothing
  secret in the database.
- "away": guest_networks doesn't include this machine: no guests, no PIN, endpoints need a
  device token.
- "upgrade": a server with the shared access key: setup needs the key; afterwards the key only
  serves devices.
"""
import glob, json, os, socket, subprocess, sys, time, urllib.error, urllib.request

B = os.environ.get("HEARTH_URL", "http://127.0.0.1:9350")
MODE, ROOT = sys.argv[1], sys.argv[2]
EP_PORT = os.environ.get("HEARTH_EP_PORT", "0")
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
    h = {"content-type": "application/json", "user-agent": "Mozilla/5.0 (X11; Linux x86_64) Firefox/140.0"}
    if cookie:
        h["cookie"] = cookie
    if bearer:
        h["authorization"] = f"Bearer {bearer}"
    r = urllib.request.Request(B + path, data=json.dumps(body).encode() if body is not None else None, method=method, headers=h)
    try:
        res = urllib.request.urlopen(r, timeout=20)
        t = res.read()
        return res.status, (json.loads(t) if t else None), res.headers
    except urllib.error.HTTPError as e:
        t = e.read()
        try:
            return e.code, json.loads(t), e.headers
        except Exception:
            return e.code, t, e.headers


def session_of(headers):
    c = headers.get("set-cookie", "") or ""
    for part in c.split(";"):
        if part.strip().startswith("hearth_session="):
            v = part.strip().split("=", 1)[1]
            return f"hearth_session={v}" if v else None
    return None


def login(name, password=None, pin=None):
    body = {"name": name}
    if password is not None:
        body["password"] = password
    if pin is not None:
        body["pin"] = pin
    code, j, h = req("/api/login", "POST", body)
    return code, j, session_of(h), h


def ws_status(extra=""):
    host, port = B.split("//")[1].split(":")
    s = socket.create_connection((host, int(port)), timeout=5)
    s.sendall(("GET /api/ws HTTP/1.1\r\nHost: x\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n"
               "Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n" + extra + "\r\n").encode())
    line = s.recv(200).decode(errors="replace").split("\r\n")[0]
    s.close()
    return line


def endpoint_admitted(name, *extra, auth=None):
    """Start a silent endpoint (null device) and say whether the server lists it."""
    p = subprocess.Popen([ROOT + "/target/release/hearth-endpoint", "--server", f"127.0.0.1:{EP_PORT}", "--name", name,
                          "--id", name.lower(), "--device", "alsa:null", *extra], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                         env={k: v for k, v in os.environ.items() if k != "HEARTH_KEY"})
    seen = False
    for _ in range(20):
        time.sleep(0.3)
        _, outs, _ = req("/api/outputs", **(auth or {}))
        if isinstance(outs, list) and any(o["name"] == name for o in outs):
            seen = True
            break
    p.terminate()
    p.wait()
    return seen


me = lambda **a: req("/api/me", **a)[1]

if MODE == "main":
    m = me()
    check("before any user: open, everyone may do everything, setup offered", m["mode"] == "open" and m["setup"] is True and m["admin"] is True and m["who"]["kind"] == "open", m)
    check("no one can add a person before the first admin", req("/api/users", "POST", {"name": "X", "role": "user", "password": "secret1"})[0] == 409)
    check("setup: a too short password", req("/api/setup", "POST", {"name": "Anna", "password": "123"})[0] == 400)
    code, j, h = req("/api/setup", "POST", {"name": "Anna", "password": "anna-pass-1", "pin": "1357"})
    admin = session_of(h)
    raw = h.get("set-cookie", "")
    check("setup creates the admin and logs them in (HttpOnly session cookie)", code == 200 and j["user"]["role"] == "admin" and admin and "HttpOnly" in raw and "SameSite=Strict" in raw, (code, j, raw))
    check("setup only once", req("/api/setup", "POST", {"name": "Eve", "password": "eve-pass-1"})[0] == 409)
    # guests: this machine is on the home network
    m = me()
    check("not logged in on the home network: a guest (listener)", m["mode"] == "users" and m["who"]["kind"] == "guest" and m["guest_here"] is True and m["admin"] is False, m)
    check("…can use the player", req("/api/zones")[0] == 200)
    check("…can't manage people", req("/api/users")[0] == 403 and req("/api/devices")[0] == 403 and req("/api/settings/access")[0] == 403)
    check("…the PIN people are offered for switching", [u["name"] for u in m["pin_users"]] == ["Anna"], m["pin_users"])
    m = me(cookie=admin)
    check("the admin, by their session", m["who"]["kind"] == "user" and m["who"]["user"]["name"] == "Anna" and m["admin"] is True and m["who"]["session"] == "web", m)
    # people
    code, ben, _ = req("/api/users", "POST", {"name": "Ben", "role": "user", "password": "ben-pass-1", "pin": "2468"}, cookie=admin)
    check("admin adds a user with a PIN", code == 200 and ben["role"] == "user" and ben["has_pin"] is True and "pw_hash" not in ben, ben)
    code, lisa, _ = req("/api/users", "POST", {"name": "Lisa", "role": "listener", "password": "lisa-pass-1"}, cookie=admin)
    check("…and a listener", code == 200 and lisa["role"] == "listener")
    check("names are unique (ignoring case)", req("/api/users", "POST", {"name": "ben", "role": "user", "password": "whatever1"}, cookie=admin)[0] == 400)
    check("a bad PIN is refused", req("/api/users", "POST", {"name": "Max", "role": "user", "password": "max-pass-1", "pin": "12ab"}, cookie=admin)[0] == 400)
    t0 = time.time()
    code, j, _, _ = login("Ben", "wrong-password")
    check("a wrong password: refused, and slowed down", code == 401 and "wrong name or password" in j["error"] and time.time() - t0 >= 0.5, (code, j, time.time() - t0))
    t0 = time.time()
    code, _, _, _ = login("Nobody", "ben-pass-1")
    check("an unknown name looks the same", code == 401 and time.time() - t0 >= 0.5)
    code, j, bens, _ = login("ben", "ben-pass-1")
    check("Ben logs in (name in any case)", code == 200 and j["user"]["name"] == "Ben" and bens)
    check("a user can't manage people", req("/api/users", cookie=bens)[0] == 403 and req("/api/users", "POST", {"name": "Z", "role": "admin", "password": "zzzzzz1"}, cookie=bens)[0] == 403)
    check("…nor make themselves admin", req(f"/api/users/{ben['id']}", "PATCH", {"role": "admin"}, cookie=bens)[0] == 403)
    code, j, benpin, _ = login("Ben", pin="2468")
    check("the PIN quick switch (home network)", code == 200 and me(cookie=benpin)["who"]["session"] == "pin")
    code, _, _, _ = login("Lisa", pin="0000")
    check("no PIN, no PIN login", code == 401)
    # admins see people with their logins
    lst = req("/api/users", cookie=admin)[1]
    check("admin lists people, with logins and no secrets", [u["name"] for u in lst] == ["Anna", "Ben", "Lisa"] and next(u for u in lst if u["name"] == "Ben")["sessions"] == 2
          and not any("hash" in k for u in lst for k in u), lst)
    sess = req("/api/me/sessions", cookie=bens)[1]
    check("my logins, this one marked, labelled by browser", len(sess) == 2 and sum(1 for x in sess if x["current"]) == 1 and any(x["label"] == "Firefox on Linux" for x in sess), sess)
    # guests off
    req("/api/settings/access", "PUT", {"guests": False}, cookie=admin)
    code, j, _ = req("/api/zones")
    check("guests off: not logged in is refused, and the client learns there are users", code == 401 and j.get("users") is True, (code, j))
    m = me()
    check("…/api/me still answers for the login page", m["who"] is None and m["guest_here"] is False and m["mode"] == "users", m)
    st = req("/api/status")[1]
    check("…status is minimal", st["authorized"] is False and st["users"] is True and st["library"] is None, st)
    check("…the WebSocket too, unless logged in", " 401 " in ws_status() and " 101 " in ws_status(f"Cookie: {bens}\r\n"))
    check("a logged-in person still gets in", req("/api/zones", cookie=bens)[0] == 200)
    # API tokens
    code, j, _ = req("/api/me/tokens", "POST", {"label": "Home Assistant"}, cookie=bens)
    tok = j["token"]
    m = me(bearer=tok)
    check("an API token works as Bearer and acts as its person", code == 200 and len(tok) == 64 and m["who"]["user"]["name"] == "Ben" and m["who"]["session"] == "api", m)
    tid = next(x["id"] for x in req("/api/me/sessions", cookie=bens)[1] if x["kind"] == "api")
    check("revoking it locks it out", req(f"/api/me/sessions/{tid}", "DELETE", cookie=bens)[0] == 204 and req("/api/zones", bearer=tok)[0] == 401)
    # device tokens
    code, j, _ = req("/api/devices", "POST", {"label": "Kitchen Pi"}, cookie=admin)
    dev, did = j["token"], j["device"]["id"]
    m = me(bearer=dev)
    check("a device token: the device gets in as a device", code == 200 and m["who"] == {"kind": "device", "label": "Kitchen Pi"} and req("/api/zones", bearer=dev)[0] == 200, m)
    check("…and can't manage people", req("/api/users", bearer=dev)[0] == 403)
    code, j, _ = req("/api/me/device", "POST", {"label": "Android app (Pixel)"}, cookie=bens)
    check("a person adds a token for their own device (the Android app)", code == 200 and j["device"]["owner"] == ben["id"] and req("/api/zones", bearer=j["token"])[0] == 200)
    if EP_PORT != "0":
        check("an endpoint on the home network connects without a token", endpoint_admitted("HomeBox", auth={"cookie": admin}))
        check("…and with a device token", endpoint_admitted("TokenBox", "--key", dev, auth={"cookie": admin}))
    devs = req("/api/devices", cookie=admin)[1]
    check("devices listed, with who added them and last use", len(devs) == 2 and devs[0]["label"] == "Kitchen Pi" and devs[0]["last_used"] and devs[1]["owner"] == ben["id"], devs)
    check("revoking a device token locks it out", req(f"/api/devices/{did}", "DELETE", cookie=admin)[0] == 204 and req("/api/zones", bearer=dev)[0] == 401)
    # changing your own password
    check("changing your password needs the current one", req("/api/me", "PATCH", {"current_password": "nope", "password": "ben-pass-2"}, cookie=bens)[0] == 403)
    code, j, _ = req("/api/me", "PATCH", {"current_password": "ben-pass-1", "password": "ben-pass-2"}, cookie=bens)
    check("…changed: your other logins end, this one stays", code == 200 and req("/api/zones", cookie=bens)[0] == 200 and req("/api/zones", cookie=benpin)[0] == 401)
    check("…the new password works, the old one not", login("Ben", "ben-pass-1")[0] == 401 and login("Ben", "ben-pass-2")[0] == 200)
    code, j, _ = req("/api/me", "PATCH", {"color": "#3987e5", "pin": None}, cookie=bens)
    check("your own colour and PIN", code == 200 and j["color"] == "#3987e5" and j["has_pin"] is False, j)
    check("a bad colour is refused", req("/api/me", "PATCH", {"color": "red"}, cookie=bens)[0] == 400)
    # admins: disable, reset, end logins
    code, j, _ = req(f"/api/users/{ben['id']}", "PATCH", {"disabled": True}, cookie=admin)
    check("disabling ends their logins and stops new ones", code == 200 and j["disabled"] and req("/api/zones", cookie=bens)[0] == 401 and login("Ben", "ben-pass-2")[0] == 401)
    req(f"/api/users/{ben['id']}", "PATCH", {"disabled": False, "password": "ben-pass-3"}, cookie=admin)
    code, _, bens, _ = login("Ben", "ben-pass-3")
    check("enabled again, with a password the admin set", code == 200)
    code, j, _ = req(f"/api/users/{ben['id']}/sessions", "DELETE", cookie=admin)
    check("ending someone's logins", code == 200 and j["ended"] >= 1 and req("/api/zones", cookie=bens)[0] == 401, j)
    code, j, _ = req(f"/api/users/{lisa['id']}", "PATCH", {"role": "user", "name": "Lisa M"}, cookie=admin)
    check("renaming and changing a role", code == 200 and j["role"] == "user" and j["name"] == "Lisa M")
    # the last admin
    code, j, _ = req("/api/users/1", "PATCH", {"role": "user"}, cookie=admin)
    check("the last admin can't stop being one", code == 409 and "at least one admin" in j["error"], (code, j))
    check("…nor be disabled, nor delete themselves", req("/api/users/1", "PATCH", {"disabled": True}, cookie=admin)[0] == 409 and req("/api/users/1", "DELETE", cookie=admin)[0] == 409)
    req(f"/api/users/{ben['id']}", "PATCH", {"role": "admin"}, cookie=admin)
    check("with a second admin, the first may step down", req("/api/users/1", "PATCH", {"role": "user"}, cookie=admin)[0] == 200)
    code, _, anna2, _ = login("Anna", "anna-pass-1")
    code, _, bena, _ = login("Ben", "ben-pass-3")
    check("deleting someone", req(f"/api/users/{lisa['id']}", "DELETE", cookie=bena)[0] == 204 and len(req("/api/users", cookie=bena)[1]) == 2)
    check("Anna is a user now: no more managing", req("/api/users", cookie=anna2)[0] == 403)
    # log out
    check("logging out ends the session", req("/api/logout", "POST", cookie=anna2)[0] == 204 and req("/api/zones", cookie=anna2)[0] == 401)
    # nothing secret in the database
    blob = b"".join(open(f, "rb").read() for f in glob.glob(os.environ["HEARTH_DB"] + "*"))
    check("passwords, PINs and tokens aren't stored in the clear", all(s.encode() not in blob for s in ["anna-pass-1", "ben-pass-3", "1357", tok, dev, bena.split("=", 1)[1]]) and b"$argon2id$" in blob)
    # wrong logins, ten in a row: locked out for a while (also with the right password)
    for i in range(10):
        login("Ben", f"guess-{i}")
    code, j, _, h = login("Ben", "ben-pass-3")
    check("after ten wrong logins the address waits (even with the right password)", code == 429 and "try again in 15 minutes" in j["error"] and int(h.get("retry-after", "0")) > 800, (code, j))
    check("…which doesn't log out anyone already in", req("/api/zones", cookie=bena)[0] == 200)

elif MODE == "away":
    code, j, h = req("/api/setup", "POST", {"name": "Anna", "password": "anna-pass-1", "pin": "1357"})
    admin = session_of(h)
    check("setup", code == 200 and admin)
    m = me()
    check("off the home network: no guests, no PIN people offered", m["who"] is None and m["guest_here"] is False and m["pin_users"] == [] and req("/api/zones")[0] == 401, m)
    code, j, _, _ = login("Anna", pin="1357")
    check("…the PIN doesn't work from outside", code == 403 and "home network" in j["error"], (code, j))
    check("…the password does", login("Anna", "anna-pass-1")[0] == 200)
    code, j, _ = req("/api/devices", "POST", {"label": "Remote box"}, cookie=admin)
    dev = j["token"]
    check("an endpoint from outside needs a device token", not endpoint_admitted("AwayBox", auth={"cookie": admin}))
    check("…and connects with one", endpoint_admitted("AwayTokenBox", "--key", dev, auth={"cookie": admin}))

elif MODE == "upgrade":
    KEY = os.environ["HEARTH_TEST_KEY"]
    m = me()
    check("with the shared key and no users: the key is asked for", m["mode"] == "key" and m["who"] is None and req("/api/zones")[0] == 401, m)
    check("setup needs the key", req("/api/setup", "POST", {"name": "Anna", "password": "anna-pass-1"})[0] == 401)
    code, j, h = req("/api/setup", "POST", {"name": "Anna", "password": "anna-pass-1"}, bearer=KEY)
    admin = session_of(h)
    check("…with the key: the admin is created", code == 200 and admin)
    m = me(bearer=KEY)
    check("afterwards the key is a device key", m["who"] == {"kind": "device", "label": "shared access key"} and m["admin"] is False and req("/api/users", bearer=KEY)[0] == 403, m)
    m = me(cookie=f"hearth_key={KEY}")
    check("…also an old browser cookie with the key: a device, not a person", m["who"]["kind"] == "device")
    code, j, _ = req("/api/login", "POST", {"key": KEY})
    check("…and logging in with the key now asks for a name and password", code == 401 and "name and password" in j["error"], (code, j))
    check("people log in with their password", login("Anna", "anna-pass-1")[0] == 200)
    check("endpoints with the key still connect", endpoint_admitted("KeyBox", "--key", KEY, auth={"cookie": admin}))
    check("…without it they don't (the key is set)", not endpoint_admitted("NoKeyBox", auth={"cookie": admin}))

print(json.dumps({"ok": ok, "fail": fail}))
