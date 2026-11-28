"""Pi image phase 7: the server role. The real server, started with the configuration
hearth-setup writes for `role = server` (only its paths and port moved to the test folder), and
next to it the real bridge as hearth-setup starts it there: no sound cards, only the screen,
buttons and power. Its screen shows the server's own sound card's zone, its knob controls it,
and the screen wakes when that zone plays."""
import importlib.machinery, importlib.util, json, os, socket, struct, subprocess, sys, time, urllib.error, urllib.parse, urllib.request

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
WORK = sys.argv[1]
TMP = os.path.join(WORK, f"serverpi-{os.getpid()}")
for d in ("media/usb-Music", "input", "data"):
    os.makedirs(os.path.join(TMP, d))
SETUP = os.path.join(ROOT, "tools/pi-image/stage-hearth/01-hearth/files/hearth-setup")
loader = importlib.machinery.SourceFileLoader("hearth_setup", SETUP)
hs = importlib.util.module_from_spec(importlib.util.spec_from_loader("hearth_setup", loader))
loader.exec_module(hs)
ok = fail = 0


def check(name, cond, info=""):
    global ok, fail
    ok, fail = (ok + 1, fail) if cond else (ok, fail + 1)
    print("PASS" if cond else "FAIL", name, "" if cond else info, flush=True)


def free_port():
    s = socket.socket()
    s.bind(("127.0.0.1", 0))
    p = s.getsockname()[1]
    s.close()
    return p


def wait(cond, timeout=10):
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


# the server, configured like on the Pi
KEY = "pi-server-key"
http_port, ep_port = free_port(), free_port()
cfg = dict(hs.DEFAULTS, role="server", key=KEY, name="Living Room Pi")
text = hs.server_toml(cfg, os.path.join(TMP, "data"), "hearth", extra=f"endpoint_port = {ep_port}\nnull_outputs = 0\n")
text = (text.replace('"0.0.0.0:9330"', f'"127.0.0.1:{http_port}"').replace("/opt/hearth/share/web", ROOT + "/web")
        .replace("/opt/hearth/share/themes", ROOT + "/themes").replace('"/media/hearth"', json.dumps(os.path.join(TMP, "media"))))
# silent: no network discovery of real speakers, no online lookups
text += "upnp = false\ncast = false\nmpd = false\nsnapcast_announce = false\nmdns_announce = false\nonline_artwork = false\nonline_info = false\nonline_genres = false\naudio_analysis = false\n"
conf = os.path.join(TMP, "hearth.toml")
open(conf, "w").write(text)
# an album "on the USB drive"
import shutil  # noqa: E402
shutil.copytree(os.path.join(WORK, "music/basic/a1"), os.path.join(TMP, "media/usb-Music/a1"))
devices = os.path.join(TMP, "devices.json")
json.dump({"outputs": [{"id": "virtual-1", "name": "Pi DAC"}]}, open(devices, "w"))
env = dict(os.environ, HEARTH_FAKE_DEVICES=devices)
B = f"http://127.0.0.1:{http_port}"
AUTH = {"authorization": f"Bearer {KEY}"}
srv = subprocess.Popen([ROOT + "/target/release/hearth", "--config", conf], env=env, stdout=open(os.path.join(WORK, "logs", "serverpi-server.log"), "w"), stderr=subprocess.STDOUT)


def api(path, body=None, method=None):
    r = urllib.request.Request(B + path, method=method or ("POST" if body is not None else "GET"),
                               data=json.dumps(body).encode() if body is not None else None, headers={"content-type": "application/json", **AUTH})
    with urllib.request.urlopen(r, timeout=15) as res:
        t = res.read()
        return json.loads(t) if t else res.status


br = None
try:
    check("the server starts with hearth-setup's configuration", wait(lambda: api("/api/status"), 15) is not None)
    me = next(x for x in api("/api/bridges") if x["this_server"])
    check("…its name from hearth.txt", me["name"] == "Living Room Pi", me["name"])
    try:
        urllib.request.urlopen(B + "/api/zones", timeout=5)
        closed = False
    except urllib.error.HTTPError as e:
        closed = e.code == 401
    check("…asks for its access key", closed)
    api("/api/library/scan", {})
    check("…plays the Pi's own sound card", wait(lambda: any(o["id"] == "local:virtual-1" for o in api("/api/outputs"))), [o["id"] for o in api("/api/outputs")])
    check("…music from the drive below /media/hearth", wait(lambda: len(api("/api/albums")) >= 1, 20))

    # the bridge next to it, as hearth-setup starts it
    args = hs.bridge_args(cfg, os.path.join(TMP, "data"), screen=True)
    args[args.index("--server") + 1] = f"127.0.0.1:{ep_port}"
    for flag, path in (("--kiosk-url-file", "kiosk.url"), ("--display-file", "screen")):
        args[args.index(flag) + 1] = os.path.join(TMP, path)
    args[args.index("--power-cmd") + 1] = "/bin/true"
    os.mkfifo(os.path.join(TMP, "input", "event0"))
    fifo = os.open(os.path.join(TMP, "input", "event0"), os.O_RDWR)
    benv = dict(env, HEARTH_KEY=KEY, HEARTH_INPUT_DIR=os.path.join(TMP, "input"), HEARTH_SCREEN_MINUTE_MS="1000")
    br = subprocess.Popen([ROOT + "/target/release/hearth-bridge", *args], env=benv, stdout=open(os.path.join(WORK, "logs", "serverpi-bridge.log"), "w"), stderr=subprocess.STDOUT)
    b = wait(lambda: next((x for x in api("/api/bridges") if not x["this_server"] and x["online"]), None), 15)
    check("the screen-and-buttons bridge connects, without sound cards", b and b["outputs"] == [] and b["same_machine"], b)
    check("…its screen shows the server's own card's zone", b and b["display"]["shown_output"] == "local:virtual-1", b and b["display"])
    url = wait(lambda: open(os.path.join(TMP, "kiosk.url")).read(), 10)
    check("…the kiosk page opens it on this machine", url and "127.0.0.1" in url and "output=local%3Avirtual-1" in url and KEY not in url, url)
    api("/api/outputs/local:virtual-1/volume", {"volume": 40})
    time.sleep(1.5)
    os.write(fifo, struct.pack("qqHHi", 0, 0, 2, 7, 2) + struct.pack("qqHHi", 0, 0, 0, 0, 0))
    check("…its knob turns the server's card up", wait(lambda: next(o for o in api("/api/outputs") if o["id"] == "local:virtual-1")["volume"] == 44), [o["volume"] for o in api("/api/outputs") if o["id"] == "local:virtual-1"])
    key = b["id"]
    api(f"/api/bridges/{key}/display", {"sleep_minutes": 1}, "PUT")
    screen = lambda: open(os.path.join(TMP, "screen")).read()
    check("…the screen goes off when idle", wait(lambda: "screen=off" in screen(), 6), screen())
    z = next(zz["id"] for zz in api("/api/zones") if any(o["id"] == "local:virtual-1" for o in zz["outputs"]))
    api(f"/api/zones/{z}/queue", {"album_id": api("/api/albums")[0]["id"], "mode": "replace"})
    check("…and wakes when the server's zone plays", wait(lambda: "screen=on" in screen(), 6), screen())
    api(f"/api/zones/{z}/control", {"action": "stop"})
    os.close(fifo)
finally:
    for p in (br, srv):
        if p and p.poll() is None:
            p.terminate()
            p.wait(5)

print(json.dumps({"failures": fail, "ok": ok}, separators=(",", ":")))
