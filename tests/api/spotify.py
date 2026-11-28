"""Spotify Connect plan, phase 2: the account login with PKCE, against fake Spotify accounts and
Web API servers (tests/fakes/fake_services.py). Client credentials refused; the client ID
checked and saved; the login started only from the page's own address, sent to Spotify with an
S256 challenge, and finished by the callback (state checked, the verifier proven to the fake);
who logged in shown, never a token; search with the account's token and the account's market;
an expired token refreshed, the rotated refresh token kept; a revoked login reported; the
Sonos-native Spotify path gone; logging out.
argv: fake services log."""
import http.client, json, os, sys, urllib.error, urllib.parse, urllib.request

B = os.environ.get("HEARTH_URL", "http://127.0.0.1:9350")
HOSTPORT = B.split("://", 1)[1]
FAKE = "http://127.0.0.1:18600"
LOG = sys.argv[1]
ok = fail = 0


def check(name, cond, info=""):
    global ok, fail
    ok, fail = (ok + 1, fail) if cond else (ok, fail + 1)
    print("PASS" if cond else "FAIL", name, "" if cond else info, flush=True)


def call(method, path, body=None, base=B):
    r = urllib.request.Request(base + path, method=method, data=json.dumps(body).encode() if body is not None else None, headers={"content-type": "application/json"})
    try:
        with urllib.request.urlopen(r, timeout=15) as res:
            t = res.read()
            return res.status, json.loads(t) if t else None
    except urllib.error.HTTPError as e:
        t = e.read()
        try:
            return e.code, json.loads(t) if t else None
        except ValueError:
            return e.code, None


def raw_get(url, host=None):
    """GET without following redirects: (status, location, body)."""
    u = urllib.parse.urlsplit(url)
    c = http.client.HTTPConnection(u.hostname, u.port, timeout=15)
    c.request("GET", u.path + (f"?{u.query}" if u.query else ""), headers={"Host": host} if host else {})
    r = c.getresponse()
    body = r.read()
    return r.status, r.getheader("location"), body


def status():
    return call("GET", "/api/spotify")[1]


def calls():
    try:
        return json.load(open(LOG))
    except Exception:
        return []


def login(origin=B):
    """The whole browser round trip: Hearth → Spotify's page → back to Hearth."""
    s, loc, body = raw_get(f"{B}/api/spotify/login?origin={urllib.parse.quote(origin)}")
    if s != 302:
        return s, loc, body
    s2, back, _ = raw_get(loc)
    if s2 != 302:
        return s2, back, b""
    return raw_get(back) + (loc,)


st = status()
check("nothing set up: no client ID, not connected", st and st["account"]["client_id"] == "" and not st["account"]["connected"], st)
c, r = call("POST", "/api/services/spotify", {"client_id": "x", "client_secret": "y", "country": "DE"})
check("client credentials are refused: Spotify uses an account login", c == 400 and "account login" in (r or {}).get("error", ""), (c, r))
c, r = call("PUT", "/api/spotify", {"client_id": "abc&x=1"})
check("a client ID that isn't one is refused", c == 400, (c, r))
s, loc, body = raw_get(f"{B}/api/spotify/login?origin={urllib.parse.quote(B)}")
check("no login without a client ID", s == 400 and b"client ID" in body, (s, body[:200]))
c, r = call("PUT", "/api/spotify", {"client_id": "testclient"})
check("the client ID is saved", c == 200 and r["account"]["client_id"] == "testclient", (c, r))

# ---- starting the login
s, loc, body = raw_get(f"{B}/api/spotify/login?origin={urllib.parse.quote('https://evil.example')}")
check("a login for another address than the page's is refused", s == 400 and b"match" in body, (s, body[:200]))
s, loc, body = raw_get(f"{B}/api/spotify/login?origin={urllib.parse.quote('http://192.168.1.5:9350')}", host="192.168.1.5:9350")
check("plain http on a LAN address: refused with a hint to use https", s == 400 and b"https" in body, (s, body[:200]))
s, loc, body = raw_get(f"{B}/api/spotify/login?origin={urllib.parse.quote(B)}")
q = {k: v[0] for k, v in urllib.parse.parse_qs(urllib.parse.urlsplit(loc or "").query).items()}
check("the login goes to Spotify's page: client ID, code + S256 challenge, scopes, state, our callback",
      s == 302 and loc.startswith(f"{FAKE}/spotify/accounts/authorize?") and q.get("client_id") == "testclient" and q.get("response_type") == "code"
      and q.get("code_challenge_method") == "S256" and len(q.get("code_challenge", "")) == 43 and "streaming" in q.get("scope", "")
      and len(q.get("state", "")) >= 32 and q.get("redirect_uri") == f"{B}/api/spotify/callback", (s, loc))

# ---- a callback with a made-up state
s, loc, _ = raw_get(f"{B}/api/spotify/callback?code=CODE-99&state=made-up")
st = status()
check("a callback with an unknown state: back to the settings, not connected, and said why",
      s == 302 and loc == "/#/settings/streaming" and not st["account"]["connected"] and "unknown" in (st["account"]["error"] or ""), (s, loc, st))

# ---- the real round trip
r = login()
s, loc = r[0], r[1]
st = status()
check("after Spotify's page: back to the settings, connected", s == 302 and loc == "/#/settings/streaming" and st["account"]["connected"], (r[:2], st))
check("who logged in is shown (name, Premium, country); the error is gone",
      st["account"]["user"] == {"id": "testuser", "display_name": "Test Listener", "product": "premium", "country": "DE"} and st["account"]["error"] is None, st)
grants = [x for x in calls() if x["path"] == "/spotify/accounts/api/token"]
check("the code was exchanged without a client secret (the fake checked the PKCE verifier)", len(grants) == 1 and grants[0]["auth"] == "", grants)
everything = json.dumps(status()) + json.dumps(call("GET", "/api/services")[1])
check("no token ever comes back from the API", "TOKEN" not in everything and "REFRESH" not in everything, everything[:300])
sv = {x["service"]: x for x in call("GET", "/api/services")[1]}
check("Spotify counts as set up for search (country from the account)", sv["spotify"]["configured"] and sv["spotify"]["country"] == "DE", sv)
s, loc, _ = raw_get(f"{B}/api/spotify/callback?code=CODE-1&state={urllib.parse.quote(urllib.parse.parse_qs(urllib.parse.urlsplit(r[3]).query)['state'][0])}")
check("the same login can't be finished twice", "unknown" in (status()["account"]["error"] or "") and status()["account"]["connected"], status())

# ---- the catalog with the account's token
c, res = call("GET", "/api/services/spotify/search?q=muse")
last = [x for x in calls() if x["path"].startswith("/spotify/v1/search")]
check("search uses the account's token and its own market", c == 200 and res["albums"][0]["title"] == "Origin of Symmetry"
      and last[-1]["auth"].startswith("Bearer UTOKEN-") and "market=from_token" in last[-1]["path"], (c, res, last[-1:]))
c, res = call("GET", "/api/services/spotify/albums/abc")
check("an album with its tracks", c == 200 and len(res["tracks"]) == 2, (c, res))

# ---- expiry and rotation
call("POST", "/spotify/control", {"expire": True}, base=FAKE)
c, res = call("GET", "/api/services/spotify/search?q=muse")
check("an expired token is refreshed on the spot", c == 200 and res["albums"], (c, res))
call("POST", "/spotify/control", {"expire": True}, base=FAKE)
c, res = call("GET", "/api/services/spotify/search?q=muse")
g = call("POST", "/spotify/control", {}, base=FAKE)[1]["grants"]
check("…again: the refresh token Spotify rotated was kept (only the newest is accepted)", c == 200 and g.count("refresh_token") == 2, (c, res, g))

# ---- Sonos-native Spotify is gone
zone = call("GET", "/api/zones")[1][0]["id"]
c, res = call("POST", f"/api/zones/{zone}/play_service", {"service": "spotify", "kind": "album", "id": "abc"})
check("Spotify no longer plays through the Sonos app's account: Hearth's Spotify devices instead", c == 400 and "Spotify devices" in (res or {}).get("error", ""), (c, res))

# ---- a revoked login
call("POST", "/spotify/control", {"revoke": True}, base=FAKE)
c, res = call("GET", "/api/services/spotify/search?q=muse")
st = status()
check("a login Spotify revoked: search fails, the settings say to connect again", c == 400 and "connect your account again" in (st["account"]["error"] or ""), (c, res, st))

# ---- a declined login
call("PUT", "/api/spotify", {"client_id": "declines"})
st = status()
check("another client ID: the login is dropped", st["account"]["client_id"] == "declines" and not st["account"]["connected"], st)
r = login()
check("declining on Spotify's page: not connected, said so", not status()["account"]["connected"] and "declined" in (status()["account"]["error"] or ""), status())

# ---- logging out
call("PUT", "/api/spotify", {"client_id": "testclient"})
login()
check("connected again", status()["account"]["connected"], status())
c, _ = call("DELETE", "/api/spotify/account")
st = status()
sv = {x["service"]: x for x in call("GET", "/api/services")[1]}
check("logged out: not connected, the client ID kept, search off", c == 204 and not st["account"]["connected"] and st["account"]["client_id"] == "testclient" and not sv["spotify"]["configured"], (c, st, sv))
c, res = call("GET", "/api/services/spotify/search?q=muse")
check("…search says it isn't connected", c == 400 and "not connected" in (res or {}).get("error", ""), (c, res))

print(json.dumps({"ok": ok, "fail": fail}))
