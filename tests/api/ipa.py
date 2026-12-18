"""FreeIPA logins and single sign-on (plan/freeipa-login.md) against tests/fakes/fake_ldap.py and
Hearth's fake Kerberos (a fake keytab and HEARTH_IPA_FAKE_GSS=1: a "ticket" is
FAKE-GSS:<principal>). argv: the fake's users file.

- An existing local admin (Romano) is linked by name: same account, local password gone.
- A new person in hearth-users gets an account (a user); hearth-admins makes an admin and back.
- Not in the groups, locked, wrong password: refused; a refused account is disabled and its
  logins end, and the next login that passes enables it again.
- Local accounts that aren't in FreeIPA keep working (Ben).
- No password changes in Hearth for linked people.
- Single sign-on: the Negotiate challenge, a ticket logs in (with Hearth's own Kerberos bind to
  read the groups), wrong realm / a service / unknown person / garbage refused; logging out
  pauses it on that browser.
"""
import base64, json, os, sys, urllib.error, urllib.request

B = os.environ.get("HEARTH_URL", "http://127.0.0.1:9350")
USERS_FILE = sys.argv[1]
ok = fail = 0


def check(name, cond, info=""):
    global ok, fail
    if cond:
        ok += 1
        print("PASS", name)
    else:
        fail += 1
        print("FAIL", name, str(info)[:2000])


def req(path, method="GET", body=None, cookie=None, headers=None):
    h = {"content-type": "application/json", "user-agent": "Mozilla/5.0 (X11; Linux x86_64) Firefox/140.0"}
    if cookie:
        h["cookie"] = cookie
    h.update(headers or {})
    r = urllib.request.Request(B + path, data=json.dumps(body).encode() if body is not None else None, method=method, headers=h)
    try:
        res = urllib.request.urlopen(r, timeout=20)
        t = res.read()
        return res.status, (json.loads(t) if t else None), res.headers
    except urllib.error.HTTPError as e:
        t = e.read()
        try:
            j = json.loads(t)
        except Exception:
            j = None
        return e.code, j, e.headers


def cookies(headers):
    out = {}
    for sc in headers.get_all("set-cookie") or []:
        k, _, v = sc.split(";")[0].partition("=")
        out[k] = (v, "Max-Age=0" in sc)
    return out


def session(headers):
    v = cookies(headers).get("hearth_session")
    return f"hearth_session={v[0]}" if v and not v[1] else None


def login(name, password):
    s, j, h = req("/api/login", "POST", {"name": name, "password": password})
    return s, j, session(h)


def people(directory):
    with open(USERS_FILE, "w") as f:
        json.dump({"users": directory}, f)


def neg(principal):
    return {"authorization": "Negotiate " + base64.b64encode(f"FAKE-GSS:{principal}".encode()).decode()}


def binds():
    try:
        with open(USERS_FILE + ".binds") as f:
            return f.read().splitlines()
    except FileNotFoundError:
        return []


D = {
    "romano": {"password": "ipa-romano", "groups": ["ipausers", "hearth-users", "hearth-admins"]},
    "anna": {"password": "ipa-anna", "groups": ["ipausers", "hearth-users"]},
    "eve": {"password": "ipa-eve", "groups": ["ipausers", "editors"]},
    "carl": {"password": "ipa-carl", "groups": ["hearth-users"], "locked": True},
}
people(D)

# ---- Hearth before: a local admin Romano (with a playlist), a local Ben who isn't in FreeIPA
s, j, h = req("/api/setup", "POST", {"name": "Romano", "password": "local-romano", "pin": "2468"})
admin = session(h)
check("the first admin, local", s == 200 and admin, (s, j))
romano_id = j["user"]["id"]
s, pl, _ = req("/api/playlists", "POST", {"name": "Romano's mix"}, cookie=admin)
check("…with a playlist of his", s == 200, (s, pl))
s, j, _ = req("/api/users", "POST", {"name": "Ben", "role": "user", "password": "local-ben"}, cookie=admin)
check("a local account Ben", s == 200, j)
s, me, _ = req("/api/me")
check("/api/me says FreeIPA and single sign-on are on", me["ipa"] is True and me["sso"] is True and me["sso_paused"] is False, me)

# ---- password logins
s, j, romano = login("romano", "ipa-romano")
check("Romano logs in with his FreeIPA password", s == 200 and romano, (s, j))
check("…into his existing account (linked by name), still admin", j["user"]["id"] == romano_id and j["user"]["ipa"] == "romano" and j["user"]["role"] == "admin", j)
s, lists, _ = req("/api/playlists", cookie=romano)
check("…which keeps his playlists", s == 200 and any(p["name"] == "Romano's mix" for p in (lists if isinstance(lists, list) else lists.get("playlists", []))), lists)
check("the old local password is gone", login("Romano", "local-romano")[0] == 401)
check("his PIN still works (home network)", req("/api/login", "POST", {"name": "Romano", "pin": "2468"})[0] == 200)
check("Romano@HOME.LAN works as a name too", login("Romano@HOME.LAN", "ipa-romano")[0] == 200)
check("Hearth bound to the directory as him", "simple romano 0" in binds(), binds())

s, j, anna = login("anna", "ipa-anna")
check("Anna (hearth-users) gets a new account, a user", s == 200 and j["user"]["name"] == "anna" and j["user"]["role"] == "user" and j["user"]["ipa"] == "anna", (s, j))
anna_id = j["user"]["id"]
check("a wrong FreeIPA password: 401", login("anna", "nope")[0] == 401)
s, j, _ = login("eve", "ipa-eve")
check("Eve (not in the groups) is refused, and told why", s == 403 and "hearth-users" in j["error"], (s, j))
s, j, _ = login("carl", "ipa-carl")
check("Carl (locked in FreeIPA) is refused", s == 403 and "locked" in j["error"], (s, j))
s, ul, _ = req("/api/users", cookie=romano)
check("no accounts for Eve and Carl", s == 200 and not any(u["name"] in ("eve", "carl") for u in ul), ul)
check("Ben (local, not in FreeIPA) still logs in", login("Ben", "local-ben")[0] == 200)
check("the users list marks who is linked", {u["name"]: u["ipa"] for u in ul} == {"anna": "anna", "Ben": None, "Romano": "romano"}, ul)

# ---- no password changes in Hearth for linked people
s, j, _ = req("/api/me", "PATCH", {"current_password": "ipa-anna", "password": "something-new"}, cookie=anna)
check("Anna can't change her password in Hearth", s == 400 and "FreeIPA" in j["error"], (s, j))
s, j, _ = req(f"/api/users/{anna_id}", "PATCH", {"password": "set-by-admin"}, cookie=romano)
check("…nor can an admin set one for her", s == 400 and "FreeIPA" in j["error"], (s, j))
check("she can still set a PIN", req("/api/me", "PATCH", {"pin": "1357"}, cookie=anna)[0] == 200)

# ---- groups follow FreeIPA at each login
D["anna"]["groups"].append("hearth-admins"); people(D)
s, j, anna = login("anna", "ipa-anna")
check("in hearth-admins: Anna is an admin", s == 200 and j["user"]["role"] == "admin", j)
D["anna"]["groups"].remove("hearth-admins"); people(D)
s, j, anna = login("anna", "ipa-anna")
check("out of it again: a user", s == 200 and j["user"]["role"] == "user", j)
D["anna"]["groups"] = ["ipausers"]; people(D)
s, j, _ = login("anna", "ipa-anna")
check("out of hearth-users: refused", s == 403, (s, j))
s, ul, _ = req("/api/users", cookie=romano)
check("…her account is disabled", next(u for u in ul if u["id"] == anna_id)["disabled"] is True, ul)
check("…and her logins ended", req("/api/me", cookie=anna)[1]["who"] in (None, {"kind": "guest", "role": "listener"}), req("/api/me", cookie=anna)[1])
D["anna"]["groups"] = ["hearth-users"]; people(D)
s, j, anna = login("anna", "ipa-anna")
check("back in the group: she logs in, enabled again", s == 200 and not j["user"]["disabled"], (s, j))
# an account an admin disabled stays disabled
req(f"/api/users/{anna_id}", "PATCH", {"disabled": True}, cookie=romano)
s, j, _ = login("anna", "ipa-anna")
check("disabled by an admin in Hearth: refused although FreeIPA says yes", s == 403 and "disabled" in j["error"], (s, j))
req(f"/api/users/{anna_id}", "PATCH", {"disabled": False}, cookie=romano)

# ---- single sign-on
s, j, h = req("/api/login/sso")
check("no ticket: 401 with the Negotiate challenge", s == 401 and h.get("www-authenticate") == "Negotiate" and j.get("sso") is True, (s, j, dict(h)))
before = len(binds())
s, j, h = req("/api/login/sso", headers=neg("anna@HOME.LAN"))
sso_anna = session(h)
check("a ticket logs Anna in", s == 200 and j["user"]["id"] == anna_id and sso_anna, (s, j))
check("…with mutual authentication", h.get("www-authenticate") == "Negotiate " + base64.b64encode(b"FAKE-AP-REP").decode(), dict(h))
check("…her groups read with Hearth's own Kerberos bind (no password)", "gssapi HTTP/hearth.home.lan@HOME.LAN" in binds()[before:], binds()[before:])
check("…a real session", req("/api/me", cookie=sso_anna)[1]["who"]["user"]["name"] == "anna")
s, j, _ = req("/api/login/sso", headers=neg("anna@OTHER.REALM"))
check("another realm: refused", s == 401, (s, j))
s, j, _ = req("/api/login/sso", headers=neg("HTTP/somehost.home.lan@HOME.LAN"))
check("a service principal: refused", s == 401, (s, j))
s, j, _ = req("/api/login/sso", headers=neg("eve@HOME.LAN"))
check("Eve's ticket: refused (not in the groups)", s == 403 and "hearth-users" in j["error"], (s, j))
s, j, _ = req("/api/login/sso", headers=neg("mallory@HOME.LAN"))
check("a person FreeIPA doesn't know: refused", s == 403, (s, j))
s, j, _ = req("/api/login/sso", headers={"authorization": "Negotiate !!!notbase64"})
check("garbage: 401", s == 401, (s, j))
s, j, _ = req("/api/login/sso", headers={"authorization": "Negotiate " + base64.b64encode(b"not a ticket").decode()})
check("a token that isn't a ticket: 401", s == 401, (s, j))
D["anna"]["groups"] = []; people(D)
s, j, _ = req("/api/login/sso", headers=neg("anna@HOME.LAN"))
check("Anna's ticket after she left the group: refused, logins ended", s == 403 and req("/api/me", cookie=sso_anna)[1]["who"] in (None, {"kind": "guest", "role": "listener"}), (s, j))
D["anna"]["groups"] = ["hearth-users"]; people(D)

# ---- logging out pauses single sign-on on that browser; a login lifts the pause
s, j, h = req("/api/login/sso", headers=neg("romano@HOME.LAN"))
rs = session(h)
s, _, h = req("/api/logout", "POST", cookie=rs)
c = cookies(h)
check("logging out pauses single sign-on here", s == 204 and c.get("hearth_sso", ("", True)) == ("off", False), c)
s, me, _ = req("/api/me", cookie="hearth_sso=off")
check("…/api/me says so", me["sso_paused"] is True and me["sso"] is True, me)
s, j, h = req("/api/login/sso", cookie="hearth_sso=off", headers=neg("romano@HOME.LAN"))
check("…the button still logs in, and lifts the pause", s == 200 and cookies(h).get("hearth_sso", ("x", False))[1] is True, (s, cookies(h)))

# ---- the access settings show FreeIPA
s, acc, _ = req("/api/settings/access", cookie=romano)
check("Settings → Users and roles shows FreeIPA", s == 200 and acc["ipa"]["users_group"] == "hearth-users" and acc["ipa"]["admins_group"] == "hearth-admins" and acc["ipa"]["sso"] is True and acc["ipa"]["realm"] == "HOME.LAN", acc)
print(json.dumps({"ok": ok, "fail": fail}))
