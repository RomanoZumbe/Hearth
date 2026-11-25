"""Pi image phase 4: setting up a bridge's screen and machine from Hearth. The real
hearth-bridge with --display-file and --power-cmd (a harmless script that only notes what it
was asked), a FIFO as its touch screen, and a minute shortened to one second:

* it offers display and power; its screen settings arrive in the display file;
* the screen goes off when idle, comes back when touched, stays on while its zone plays;
* switched off it stays dark; it can show another speaker's zone;
* restart and shut down reach the power command; bad values are refused."""
import json, os, struct, subprocess, sys, time, urllib.error, urllib.parse, urllib.request

B = os.environ.get("HEARTH_URL", "http://127.0.0.1:9350")
EP_PORT = int(os.environ.get("HEARTH_EP_PORT", "19366"))
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
WORK = sys.argv[1]
TMP = os.path.join(WORK, f"screen-{os.getpid()}")
os.makedirs(os.path.join(TMP, "input"))
DEVICES, STATE = os.path.join(TMP, "devices.json"), os.path.join(TMP, "state.json")
SCREEN, URLFILE, POWERLOG = os.path.join(TMP, "screen"), os.path.join(TMP, "kiosk.url"), os.path.join(TMP, "power.log")
LOG = os.path.join(WORK, "logs", "screen-bridge.log")
ok = fail = 0


def check(name, cond, info=""):
    global ok, fail
    ok, fail = (ok + 1, fail) if cond else (ok, fail + 1)
    print("PASS" if cond else "FAIL", name, "" if cond else info, flush=True)


def api(path, body=None, method=None):
    r = urllib.request.Request(B + path, method=method or ("POST" if body is not None else "GET"),
                               data=json.dumps(body).encode() if body is not None else None, headers={"content-type": "application/json"})
    with urllib.request.urlopen(r, timeout=15) as res:
        t = res.read()
        return json.loads(t) if t else res.status


def status(path, body, method="PUT"):
    try:
        api(path, body, method)
        return 200
    except urllib.error.HTTPError as e:
        return e.code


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


def screen():
    try:
        return dict(l.split("=", 1) for l in open(SCREEN).read().split())
    except OSError:
        return {}


def bridge():
    return next((b for b in api("/api/bridges") if b["id"] == "den"), None)


def touch():
    # struct input_event on 64-bit Linux: timeval (16 bytes), type, code, value: a key press
    os.write(fifo, struct.pack("qqHHi", 0, 0, 1, 330, 1))


with open(DEVICES, "w") as f:
    json.dump({"outputs": [{"id": "virtual-1", "name": "DAC"}]}, f)
with open(os.path.join(TMP, "power"), "w") as f:
    f.write(f"#!/bin/sh\necho \"$1\" >> {POWERLOG}\n")
os.chmod(os.path.join(TMP, "power"), 0o755)
os.mkfifo(os.path.join(TMP, "input", "event0"))
fifo = os.open(os.path.join(TMP, "input", "event0"), os.O_RDWR)  # a writer, so the bridge's open doesn't wait
env = dict(os.environ, HEARTH_FAKE_DEVICES=DEVICES, HEARTH_INPUT_DIR=os.path.join(TMP, "input"), HEARTH_SCREEN_MINUTE_MS="1000")
br = subprocess.Popen([os.environ.get("HEARTH_BRIDGE_BIN", ROOT + "/target/release/hearth-bridge"), "--server", f"127.0.0.1:{EP_PORT}",
                       "--name", "Den", "--id", "den", "--state", STATE, "--kiosk-url-file", URLFILE, "--display-file", SCREEN,
                       "--power-cmd", os.path.join(TMP, "power"), "--no-system-sound", "--no-inputs"],
                      env=env, stdout=open(LOG, "w"), stderr=subprocess.STDOUT)
try:
    b = wait(lambda: (lambda b: b if b and b["online"] and b["outputs"] else None)(bridge()), 15)
    check("the bridge offers its screen and restart/shut down", b and {"display", "power"} <= set(b["features"]), b and b["features"])
    check("…screen on by default, nothing else set", b and b["display"]["on"] and b["display"]["rotate"] is None and b["display"]["sleep_minutes"] == 0, b and b["display"])
    check("…shows its own card's zone", b and b["display"]["shown_output"] == "br:den:virtual-1", b and b["display"])
    check("the display file starts with the screen on", wait(lambda: screen() == {"screen": "on"}), screen())

    # settings reach the display file
    r = api("/api/bridges/den/display", {"rotate": 90, "brightness": 40}, "PUT")
    check("rotation set", r["display"]["rotate"] == 90, r["display"])
    want_b = "40" if "brightness" in b["features"] else None  # only machines with a backlight
    check("…in the display file", wait(lambda: screen().get("rotate") == "90" and screen().get("brightness") == want_b), screen())
    r = api("/api/bridges/den/display", {"rotate": None}, "PUT")
    check("rotation back to the machine's own", r["display"]["rotate"] is None and wait(lambda: "rotate" not in screen()), (r["display"], screen()))

    # idle: off after a "minute" (1 s here), touched: on again
    api("/api/bridges/den/display", {"sleep_minutes": 1}, "PUT")
    check("idle: the screen goes off", wait(lambda: screen().get("screen") == "off", 5), screen())
    touch()
    check("touched: on again", wait(lambda: screen().get("screen") == "on", 3), screen())
    check("…and off again when left alone", wait(lambda: screen().get("screen") == "off", 5), screen())

    # its zone plays: on, and it stays on
    zone = next(z["id"] for z in api("/api/zones") if any(o["id"] == "br:den:virtual-1" for o in z["outputs"]))
    album = api("/api/albums")[0]
    api(f"/api/zones/{zone}/queue", {"album_id": album["id"], "mode": "replace"})
    check("its zone plays: the screen wakes", wait(lambda: screen().get("screen") == "on", 6), screen())
    time.sleep(2.5)
    check("…and stays on while it plays", screen().get("screen") == "on", screen())
    api(f"/api/zones/{zone}/control", {"action": "stop"})
    check("stopped: off after the idle time", wait(lambda: screen().get("screen") == "off", 6), screen())

    # switched off: dark, even when touched
    api("/api/bridges/den/display", {"on": False, "sleep_minutes": 0}, "PUT")
    touch()
    time.sleep(1)
    check("switched off: stays dark when touched", screen().get("screen") == "off", screen())
    r = api("/api/bridges/den/display", {"on": True}, "PUT")
    check("switched on again", r["display"]["on"] and wait(lambda: screen().get("screen") == "on"), screen())

    # another speaker's zone
    other = next(o["id"] for z in api("/api/zones") for o in z["outputs"] if not o["id"].startswith("br:den:"))
    r = api("/api/bridges/den/display", {"output": other}, "PUT")
    check("it can show another speaker's zone", r["display"]["shown_output"] == other, r["display"])
    check("…its screen opens that zone", wait(lambda: "output=" + urllib.parse.quote(other, safe="") in open(URLFILE).read()), open(URLFILE).read())
    r = api("/api/bridges/den/display", {"output": None}, "PUT")
    check("…and back to its own", r["display"]["shown_output"] == "br:den:virtual-1" and wait(lambda: "output=br%3Aden%3Avirtual-1" in open(URLFILE).read()))

    # the appliance look and a view of its own: settings of the screen, read by its page; the
    # page's address stays the same, so the screen's browser doesn't restart
    url_before = open(URLFILE).read()
    check("the page names its screen", "screen=den" in url_before, url_before)
    check("appliance look on by default", r["display"]["appliance"] is True)
    r = api("/api/bridges/den/display", {"appliance": False, "view": "vu"}, "PUT")
    check("…switched off, and the VU meter as its own view", r["display"]["appliance"] is False and r["display"]["view"] == "vu", r["display"])
    time.sleep(1)
    check("…the page's address unchanged (no browser restart)", open(URLFILE).read() == url_before, open(URLFILE).read())
    check("…unknown views refused", status("/api/bridges/den/display", {"view": "radio"}) == 400)
    r = api("/api/bridges/den/display", {"appliance": True, "view": None}, "PUT")
    check("…back to the defaults", r["display"]["appliance"] is True and r["display"]["view"] is None, r["display"])

    # restart and shut down: the power command is run (here it only notes it)
    check("restart", api("/api/bridges/den/power", {"action": "reboot"}) == 202)
    check("…reaches the power command", wait(lambda: open(POWERLOG).read() == "reboot\n"), os.path.exists(POWERLOG) and open(POWERLOG).read())
    api("/api/bridges/den/power", {"action": "poweroff"})
    check("shut down reaches it too", wait(lambda: open(POWERLOG).read() == "reboot\npoweroff\n"))

    # refused
    check("bad rotation refused", status("/api/bridges/den/display", {"rotate": 45}) == 400)
    check("bad brightness refused", status("/api/bridges/den/display", {"brightness": 101}) == 400)
    check("unknown power action refused", status("/api/bridges/den/power", {"action": "selfdestruct"}, "POST") == 400)
    check("no restart for an unknown bridge", status("/api/bridges/nobody/power", {"action": "reboot"}, "POST") in (400, 404))
    check("the power command was not run for those", open(POWERLOG).read() == "reboot\npoweroff\n")

    # the settings are kept on the server
    br.terminate()
    br.wait(5)
    b = wait(lambda: (lambda b: b if b and not b["online"] else None)(bridge()), 5)
    check("settings kept while it is offline", b and b["display"]["on"] and b["display"]["sleep_minutes"] == 0 and b["display"]["output"] is None, b and b["display"])
finally:
    if br.poll() is None:
        br.terminate()
        br.wait(5)
    os.close(fifo)

print(json.dumps({"failures": fail, "ok": ok}, separators=(",", ":")))
