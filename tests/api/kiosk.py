"""Pi image phase 2: a bridge with a screen. The real hearth-bridge with --kiosk-url-file
against a server with an access key: it writes the page its screen should open (server
address, web port, the zone of its first card that is on, a kiosk token instead of the key);
the token logs in like the key, a wrong one doesn't; switching that card off moves the page to
the next card. A bridge without a screen gets no kiosk message (older bridges would not know it)."""
import http.cookiejar, json, os, subprocess, sys, time, urllib.error, urllib.parse, urllib.request

sys.path.insert(0, os.path.join(os.path.dirname(__file__), "..", "fakes"))
from fake_bridge import FakeBridge  # noqa: E402

B = os.environ.get("HEARTH_URL", "http://127.0.0.1:9350")
EP_PORT = int(os.environ.get("HEARTH_EP_PORT", "19364"))
KEY = os.environ.get("HEARTH_TEST_KEY", "kiosk-key-1")
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
WORK = sys.argv[1]
DEVICES = os.path.join(WORK, f"kiosk-devices-{os.getpid()}.json")
STATE = os.path.join(WORK, f"kiosk-state-{os.getpid()}.json")
URLFILE = os.path.join(WORK, f"kiosk-{os.getpid()}", "kiosk.url")
LOG = os.path.join(WORK, "logs", "kiosk-bridge.log")
AUTH = {"authorization": f"Bearer {KEY}"}
ok = fail = 0


def check(name, cond, info=""):
    global ok, fail
    ok, fail = (ok + 1, fail) if cond else (ok, fail + 1)
    print("PASS" if cond else "FAIL", name, "" if cond else info, flush=True)


def call(method, path, body=None, headers=AUTH):
    r = urllib.request.Request(B + path, method=method, data=json.dumps(body).encode() if body is not None else None, headers={"content-type": "application/json", **headers})
    with urllib.request.urlopen(r, timeout=15) as res:
        t = res.read()
        return json.loads(t) if t else None


def wait(cond, timeout=10):
    timeout *= int(os.environ.get("HEARTH_SLOW", "1"))  # emulated (qemu) builds are slower
    end = time.time() + timeout
    while time.time() < end:
        try:
            v = cond()
            if v:
                return v
        except Exception:
            pass
        time.sleep(0.2)
    return None


def page():
    try:
        return open(URLFILE).read().strip()
    except OSError:
        return None


with open(DEVICES, "w") as f:
    json.dump({"outputs": [{"id": "virtual-1", "name": "DAC One"}, {"id": "virtual-2", "name": "DAC Two"}]}, f)
env = dict(os.environ, HEARTH_FAKE_DEVICES=DEVICES)
br = subprocess.Popen([os.environ.get("HEARTH_BRIDGE_BIN", ROOT + "/target/release/hearth-bridge"), "--server", f"127.0.0.1:{EP_PORT}", "--name", "Den",
                       "--id", "den", "--state", STATE, "--key", KEY, "--kiosk-url-file", URLFILE, "--no-system-sound", "--no-inputs"],
                      env=env, stdout=open(LOG, "w"), stderr=subprocess.STDOUT)
try:
    url = wait(page, 15)
    check("the bridge writes the page for its screen", url is not None, url)
    u = urllib.parse.urlsplit(url or "")
    q = urllib.parse.parse_qs(u.query)
    port = urllib.parse.urlsplit(B).port
    check("…on the server's address and web port, Now Playing", u.scheme == "http" and u.hostname == "127.0.0.1" and u.port == port and u.fragment == "/now", url)
    check("…kiosk mode for its first card's zone", q.get("kiosk") == ["1"] and q.get("output") == ["br:den:virtual-1"], q)
    token = (q.get("token") or [""])[0]
    check("…with a kiosk token, not the access key", len(token) == 32 and token != KEY and KEY not in (url or ""), token)

    # the token logs in like the key; the session cookie then works for the API
    jar = http.cookiejar.CookieJar()
    opener = urllib.request.build_opener(urllib.request.HTTPCookieProcessor(jar))
    req = urllib.request.Request(B + "/api/login", method="POST", data=json.dumps({"key": token}).encode(), headers={"content-type": "application/json"})
    res = opener.open(req, timeout=10)
    check("login with the kiosk token", res.status == 204 and any(c.name == "hearth_key" and c.value == token for c in jar), [c.name for c in jar])
    zones = json.loads(opener.open(B + "/api/zones", timeout=10).read())
    check("…then the API answers", isinstance(zones, list) and any(o["id"] == "br:den:virtual-1" for z in zones for o in z["outputs"]))
    try:
        call("POST", "/api/login", {"key": "0" * 32}, headers={})
        bad = False
    except urllib.error.HTTPError as e:
        bad = e.code == 401
    check("a wrong token is refused", bad)
    try:
        call("GET", "/api/zones", headers={})
        open_ = True
    except urllib.error.HTTPError as e:
        open_ = e.code != 401
    check("without anything the API stays closed", not open_)

    # switching the card off moves the screen to the next one
    call("PUT", "/api/bridges/den/devices/virtual-1", {"enabled": False})
    check("card off: the screen shows the next card's zone", wait(lambda: "output=br%3Aden%3Avirtual-2" in (page() or ""), 6), page())
    call("PUT", "/api/bridges/den/devices/virtual-1", {"enabled": True})
    check("card on again: back to the first", wait(lambda: "output=br%3Aden%3Avirtual-1" in (page() or ""), 6), page())
    check("the token stays the same", (urllib.parse.parse_qs(urllib.parse.urlsplit(page()).query).get("token") or [""])[0] == token)

    # a bridge without a screen gets no kiosk message
    fb = FakeBridge(EP_PORT, id="plain", name="Plain", outputs=[{"dev": "virtual-1", "name": "DAC", "max_rate": 48000}], key=KEY)
    check("a bridge without a screen connects", fb.connected.wait(5))
    time.sleep(1.5)
    check("…and gets no kiosk message", not any(e[0] == "kiosk" for e in fb.log), fb.log)
    fb.close()
finally:
    br.terminate()
    br.wait(5)

print(json.dumps({"failures": fail, "ok": ok}, separators=(",", ":")))
