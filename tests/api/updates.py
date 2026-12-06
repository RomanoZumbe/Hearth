"""Release plan, phase 7: the update notice and bridge builds from releases, against a fake
GitHub releases API (tests/fakes/fake_releases.py): nothing real is asked.

Three servers in turn, started here with `HEARTH_TEST_VERSION` standing in for their version:
1. The check switched off in the config: no request at all, and it can't be switched on in
   the app.
2. A release install (1.2.0, release archive): pre-releases and drafts aren't offered; this
   version's bridge builds are fetched and checked against SHA256SUMS (a wrong sum is refused),
   then served and offered to an older bridge; a newer release shows the notice with notes and
   the archive's update steps; switched off in Settings, no more requests.
3. A pre-release install (1.3.0-rc.1, Docker): a newer release candidate is offered.
argv: the hearth binary, the work folder, the fake's port."""
import hashlib, json, os, subprocess, sys, time, urllib.error, urllib.request

sys.path.insert(0, os.path.join(os.path.dirname(__file__), "..", "fakes"))
from fake_bridge import FakeBridge  # noqa: E402

BIN, WORK, FPORT = sys.argv[1], sys.argv[2], int(sys.argv[3])
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
FAKE = f"http://127.0.0.1:{FPORT}"
ok = fail = 0
B = None


def check(name, cond, info=""):
    global ok, fail
    ok, fail = (ok + 1, fail) if cond else (ok, fail + 1)
    print("PASS" if cond else "FAIL", name, "" if cond else str(info)[:800], flush=True)


def http(url, method="GET", body=None, cookie=None):
    h = {"content-type": "application/json"}
    if cookie:
        h["cookie"] = cookie
    r = urllib.request.Request(url, data=json.dumps(body).encode() if body is not None else None, method=method, headers=h)
    try:
        res = urllib.request.urlopen(r, timeout=60)
        t = res.read()
        ctype = res.headers.get("content-type", "")
        return res.status, (json.loads(t) if t and ctype.startswith("application/json") else t), res.headers
    except urllib.error.HTTPError as e:
        t = e.read()
        try:
            return e.code, json.loads(t), e.headers
        except Exception:
            return e.code, t, e.headers


def api(path, method="GET", body=None, cookie=None):
    return http(B + path, method, body, cookie)


def fake(path, body=None):
    return http(FAKE + path, "POST" if body is not None else "GET", body)[1]


def free_port():
    import socket
    s = socket.socket()
    s.bind(("127.0.0.1", 0))
    p = s.getsockname()[1]
    s.close()
    return p


def start(name, version, extra):
    """A silent test server with this config, the check's switch from `extra`."""
    global B
    port = free_port()
    B = f"http://127.0.0.1:{port}"
    cfg = os.path.join(WORK, f"updates-{name}-{os.getpid()}.toml")
    lines = [f'listen = "127.0.0.1:{port}"', f'music_dirs = ["{WORK}/music/basic"]', f'database = "{WORK}/updates-{name}-{os.getpid()}.db"',
             f'web_root = "{ROOT}/web"', f'themes_dir = "{ROOT}/themes"', "local_outputs = false", "upnp = false", "mpd = false", "cast = false",
             "capture = false", "inputs = false", "online_artwork = false", "online_info = false", "online_genres = false", "audio_analysis = false",
             "snapcast_announce = false", "mdns_announce = false", "artist_news = false", f'plugins_dir = "{WORK}/no-plugins"', "null_outputs = 1",
             f'release_api = "{FAKE}"'] + extra
    if not any(x.startswith("endpoint_port") for x in extra):
        lines.append("endpoint_port = 0")  # never the default port (a real Hearth may use it)
    open(cfg, "w").write("\n".join(lines) + "\n")
    env = dict(os.environ, HEARTH_TEST_VERSION=version)
    env.pop("HEARTH_UPDATE_CHECK", None)  # the config decides here
    log = open(os.path.join(WORK, "logs", f"updates-{name}-server.log"), "w")
    p = subprocess.Popen([BIN, "--config", cfg], env=env, stdout=log, stderr=subprocess.STDOUT)
    for _ in range(100):
        try:
            if api("/api/status")[0] == 200:
                break
        except Exception:
            pass
        time.sleep(0.2)
    return p


def stop(p):
    p.terminate()
    try:
        p.wait(10)
    except subprocess.TimeoutExpired:
        p.kill()


def sha(b):
    return hashlib.sha256(b).hexdigest()


def downloads():
    return [x["path"] for x in fake("/_log") if x["path"].startswith("/download/") and x["path"].endswith(".tar.gz")]


# ---- 1. switched off in the config
fake("/_log/clear", {})
fake("/_scenario", {"releases": [{"tag": "v1.2.0"}, {"tag": "v1.2.1"}]})
p = start("off", "1.2.0", ["update_check = false"])
try:
    code, u, _ = api("/api/updates")
    check("off in the config: the check is off, and says why", code == 200 and u["enabled"] is False and u["config_off"] is True and u["available"] is False and u["latest"] is None, u)
    check("…the version is the one running", u["current"] == "1.2.0" and u["prerelease"] is False, u)
    code, body, _ = api("/api/updates/check", "POST", {})
    check("…checking now is refused", code == 409, (code, body))
    code, body, _ = api("/api/updates", "PUT", {"enabled": True})
    check("…and it can't be switched on in the app", code == 409 and "update_check" in json.dumps(body), (code, body))
    check("…no request reached the release API", fake("/_log") == [], fake("/_log"))
finally:
    stop(p)

# ---- 2. a release install, 1.2.0 from the release archive
builds = os.path.join(WORK, f"updates-builds-{os.getpid()}")
ep = free_port()
fake("/_scenario", {"releases": [{"tag": "v1.1.0"}, {"tag": "v1.2.0"}, {"tag": "v1.3.0-rc.1", "prerelease": True}, {"tag": "v1.4.0", "draft": True}],
                    "bad_sums": ["hearth-1.2.0-linux-aarch64.tar.gz"]})
p = start("release", "1.2.0", ["update_check = true", 'install_type = "archive"', f'bridge_builds = "{builds}"', f"endpoint_port = {ep}"])
bridges = []
try:
    code, u, _ = api("/api/updates")
    check("on: not checked yet (the first check waits a minute after the start)", code == 200 and u["enabled"] and u["checked"] is None and u["source"] == FAKE, u)
    code, u, _ = api("/api/updates/check", "POST", {})
    check("checking now: done, no error", code == 200 and u["checked"] and u["error"] is None, u)
    check("…a release install isn't offered the pre-release (or the draft): up to date", u["available"] is False and u["latest"] is None, u)
    asked = [x for x in fake("/_log") if x["path"].startswith("/releases")]
    check("…the releases were asked for, with Hearth's User-Agent", asked and asked[0]["agent"].startswith("Hearth/"), asked)
    st = {b["arch"]: b for b in u["bridges"]}
    check("this version's bridge builds: x86_64 taken from the release", st.get("x86_64", {}).get("state") == "ready" and st["x86_64"]["version"] == "1.2.0", u["bridges"])
    check("…aarch64 refused: its checksum doesn't match SHA256SUMS", st.get("aarch64", {}).get("state") == "failed" and "checksum" in st["aarch64"]["message"], u["bridges"])
    want_x86 = fake("/_bridge/1.2.0/x86_64")
    listed = api("/api/bridge-builds")[1]
    check("…only the good one is offered, with the bridge's checksum", listed == [{"arch": "x86_64", "version": "1.2.0", "size": len(want_x86), "sha256": sha(want_x86)}], listed)
    check("…nothing was written for aarch64", not os.path.exists(os.path.join(builds, "hearth-bridge-aarch64")) and not os.path.exists(os.path.join(builds, "hearth-bridge-aarch64.version")))
    code, body, _ = api("/bridge/x86_64/hearth-bridge")
    check("…and bridges can download it", code == 200 and body == want_x86, (code, body[:80] if isinstance(body, bytes) else body))
    check("…executable, like a published build", os.access(os.path.join(builds, "hearth-bridge-x86_64"), os.X_OK))

    # the sum is fixed, and 1.2.1 is out
    fake("/_scenario", {"releases": [{"tag": "v1.1.0"}, {"tag": "v1.2.0"}, {"tag": "v1.2.1", "body": "## Highlights\n- fixes for 1.2.1"}, {"tag": "v1.3.0-rc.1", "prerelease": True}]})
    before = len(downloads())
    code, u, _ = api("/api/updates/check", "POST", {})
    check("a newer release: the notice", code == 200 and u["available"] is True and u["latest"]["version"] == "1.2.1" and u["latest"]["prerelease"] is False, u)
    check("…with its notes and its page", "fixes for 1.2.1" in u["latest"]["notes"] and u["latest"]["url"].endswith("/v1.2.1") and u["latest"]["name"] == "Hearth 1.2.1", u["latest"])
    steps = " | ".join(u["install"]["steps"])
    check("…and how to update a release archive install", u["install"]["type"] == "archive" and "hearth-1.2.1-linux-" in steps and "install.sh --server" in steps and f"{FAKE}/download/v1.2.1/" in steps, u["install"])
    st = {b["arch"]: b for b in u["bridges"]}
    check("…the aarch64 build is taken now; the x86_64 one wasn't downloaded again", st["aarch64"]["state"] == "ready" and st["x86_64"]["state"] == "ready"
          and downloads()[before:] == ["/download/v1.2.0/hearth-1.2.0-linux-aarch64.tar.gz"], (u["bridges"], downloads()[before:]))
    listed = {b["arch"]: b for b in api("/api/bridge-builds")[1]}
    want_arm = fake("/_bridge/1.2.0/aarch64")
    check("…both builds offered, 1.2.0 (this server's version, not the newer release)", set(listed) == {"aarch64", "x86_64"} and listed["aarch64"]["sha256"] == sha(want_arm) and all(b["version"] == "1.2.0" for b in listed.values()), listed)

    # offered to bridges: an older one, one that runs this version
    old = FakeBridge(ep, id="pi", name="Pi", arch="aarch64", features=["update"], version="1.1.0")
    same = FakeBridge(ep, id="den", name="Den", arch="x86_64", features=["update"], version="1.2.0")
    bridges = [old, same]

    def bridge(i):
        return next((b for b in api("/api/bridges")[1] if b["id"] == i and b["online"]), None)

    t = time.time() + 10
    while time.time() < t and not (bridge("pi") and bridge("den")):
        time.sleep(0.2)
    pi = bridge("pi")
    check("Settings → Speakers: the older bridge is offered the build from the release", pi and pi["update"] == {"version": "1.2.0", "size": len(want_arm)}, pi)
    den = bridge("den")
    check("…a bridge that runs this version isn't", den and den["update"] is None, den)
    code, body, _ = api("/api/bridges/pi/update", "POST", {})
    check("…updating it hands over that build", code == 202 and body == {"version": "1.2.0"}, (code, body))

    # switched off in Settings → About and updates
    code, u, _ = api("/api/updates", "PUT", {"enabled": False})
    check("switched off in the app: no notice", code == 200 and u["enabled"] is False and u["config_off"] is False and u["available"] is False and u["latest"] is None, u)
    n = len(fake("/_log"))
    check("…checking now is refused, and nothing is asked", api("/api/updates/check", "POST", {})[0] == 409 and len(fake("/_log")) == n)
    code, u, _ = api("/api/updates", "PUT", {"enabled": True})
    check("…on again: the notice is back", code == 200 and u["enabled"] and u["available"] and u["latest"]["version"] == "1.2.1", u)

    # only admins
    _, _, h = api("/api/setup", "POST", {"name": "Admin", "password": "admin-pass-1"})
    admin = h.get("set-cookie").split(";")[0]
    check("with accounts: only admins see it", api("/api/updates")[0] in (401, 403) and api("/api/updates", cookie=admin)[0] == 200)
finally:
    for b in bridges:
        try:
            b.close()
        except Exception:
            pass
    stop(p)

# ---- 3. a pre-release install (Docker)
builds2 = os.path.join(WORK, f"updates-builds-pre-{os.getpid()}")
fake("/_scenario", {"releases": [{"tag": "v1.2.1"}, {"tag": "v1.3.0-rc.1", "prerelease": True}, {"tag": "v1.3.0-rc.2", "prerelease": True}]})
p = start("pre", "1.3.0-rc.1", ["update_check = true", 'install_type = "docker"', f'bridge_builds = "{builds2}"'])
try:
    code, u, _ = api("/api/updates/check", "POST", {})
    check("a pre-release install is offered the newer release candidate", code == 200 and u["prerelease"] is True and u["available"] and u["latest"]["version"] == "1.3.0-rc.2" and u["latest"]["prerelease"], u)
    check("…with Docker's update steps", u["install"]["type"] == "docker" and u["install"]["steps"] == ["docker compose pull", "docker compose up -d"], u["install"])
    check("…and its own release's bridge builds", sorted((b["arch"], b["version"], b["state"]) for b in u["bridges"]) == [("aarch64", "1.3.0-rc.1", "ready"), ("x86_64", "1.3.0-rc.1", "ready")], u["bridges"])
finally:
    stop(p)

print(json.dumps({"ok": ok, "fail": fail}))
