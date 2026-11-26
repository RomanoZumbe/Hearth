"""Pi image phase 6: buttons, a knob and a remote on the bridge. The real hearth-bridge with
--controls; a FIFO stands in for the input devices (gpio-key, rotary-encoder, gpio-ir, a
keyboard), fed with Linux input events:

* knob steps and volume keys move the volume of the bridge's zone (every speaker in it);
* play/pause, next and mute act on that zone;
* releases, touches and mouse movement do nothing;
* switched off in Hearth, they are ignored (and still shown as last used)."""
import json, os, struct, subprocess, sys, time, urllib.error, urllib.request

B = os.environ.get("HEARTH_URL", "http://127.0.0.1:9350")
EP_PORT = int(os.environ.get("HEARTH_EP_PORT", "19369"))
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
WORK = sys.argv[1]
TMP = os.path.join(WORK, f"controls-{os.getpid()}")
os.makedirs(os.path.join(TMP, "input"))
LOG = os.path.join(WORK, "logs", "controls-bridge.log")
CARD = "br:pi:virtual-1"
ok = fail = 0

EV_KEY, EV_REL = 1, 2
REL_X, REL_DIAL = 0, 7
KEY = {"mute": 113, "voldown": 114, "volup": 115, "next": 163, "playpause": 164, "touch": 330}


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


def wait(cond, timeout=8):
    timeout *= int(os.environ.get("HEARTH_SLOW", "1"))  # emulated (qemu) builds are slower
    end = time.time() + timeout
    while time.time() < end:
        try:
            v = cond()
            if v:
                return v
        except Exception:
            pass
        time.sleep(0.15)
    return None


def event(kind, code, value):
    # struct input_event on 64-bit Linux, then a SYN report like real devices send
    os.write(fifo, struct.pack("qqHHi", 0, 0, kind, code, value) + struct.pack("qqHHi", 0, 0, 0, 0, 0))


def press(key):
    event(EV_KEY, KEY[key], 1)
    event(EV_KEY, KEY[key], 0)


def out(oid):
    return next(o for o in api("/api/outputs") if o["id"] == oid)


def zone_of(oid):
    return next(z for z in api("/api/zones") if any(o["id"] == oid for o in z["outputs"]))


def bridge():
    return next((b for b in api("/api/bridges") if b["id"] == "pi"), None)


def last_control():
    return ((bridge() or {}).get("controls") or {}).get("last") or {}


devices = os.path.join(TMP, "devices.json")
json.dump({"outputs": [{"id": "virtual-1", "name": "DAC"}]}, open(devices, "w"))
os.mkfifo(os.path.join(TMP, "input", "event0"))
fifo = os.open(os.path.join(TMP, "input", "event0"), os.O_RDWR)
env = dict(os.environ, HEARTH_FAKE_DEVICES=devices, HEARTH_INPUT_DIR=os.path.join(TMP, "input"))
br = subprocess.Popen([os.environ.get("HEARTH_BRIDGE_BIN", ROOT + "/target/release/hearth-bridge"), "--server", f"127.0.0.1:{EP_PORT}",
                       "--name", "Pi", "--id", "pi", "--state", os.path.join(TMP, "state.json"), "--controls", "--no-system-sound", "--no-inputs"],
                      env=env, stdout=open(LOG, "w"), stderr=subprocess.STDOUT)
try:
    b = wait(lambda: (lambda b: b if b and b["online"] and b["outputs"] else None)(bridge()), 15)
    check("the bridge offers buttons and remote, used by default", b and "controls" in b["features"] and b["controls"]["enabled"], b and (b["features"], b.get("controls")))
    wait(lambda: any(o["id"] == CARD for o in api("/api/outputs")), 10)
    time.sleep(1.5)  # the bridge looks for input devices every few seconds
    api(f"/api/outputs/{CARD}/volume", {"volume": 50})

    # the knob and the volume keys
    event(EV_REL, REL_DIAL, 3)
    check("knob turned 3 steps: +6 %", wait(lambda: out(CARD)["volume"] == 56, 8), out(CARD)["volume"])
    check("…shown as last used", wait(lambda: last_control().get("action") == "volume +6"), last_control())
    event(EV_REL, REL_DIAL, -1)
    check("one step back: −2 %", wait(lambda: out(CARD)["volume"] == 54), out(CARD)["volume"])
    press("voldown")
    check("volume key: −2 %", wait(lambda: out(CARD)["volume"] == 52), out(CARD)["volume"])
    event(EV_KEY, KEY["volup"], 1)
    event(EV_KEY, KEY["volup"], 2)  # held: repeats
    event(EV_KEY, KEY["volup"], 2)
    event(EV_KEY, KEY["volup"], 0)
    check("held volume key keeps going", wait(lambda: out(CARD)["volume"] == 58), out(CARD)["volume"])

    # not controls
    event(EV_REL, REL_X, 40)  # a mouse
    press("touch")
    event(EV_KEY, KEY["playpause"], 0)  # a release alone
    time.sleep(1)
    check("mouse, touch and releases change nothing", out(CARD)["volume"] == 58 and zone_of(CARD)["state"] != "playing", (out(CARD)["volume"], zone_of(CARD)["state"]))

    # play/pause, next, mute
    z = zone_of(CARD)["id"]
    album = next(a for a in api("/api/albums") if a.get("track_count", 2) >= 2)
    api(f"/api/zones/{z}/queue", {"album_id": album["id"], "mode": "replace"})
    wait(lambda: api(f"/api/zones/{z}")["state"] == "playing")
    press("playpause")
    check("play/pause button: paused", wait(lambda: api(f"/api/zones/{z}")["state"] == "paused"), api(f"/api/zones/{z}")["state"])
    press("playpause")
    check("…and playing again", wait(lambda: api(f"/api/zones/{z}")["state"] == "playing"), api(f"/api/zones/{z}")["state"])
    i0 = api(f"/api/zones/{z}")["index"]
    press("next")
    check("next button: next track", wait(lambda: api(f"/api/zones/{z}")["index"] == i0 + 1), (i0, api(f"/api/zones/{z}")["index"]))
    press("mute")
    check("mute button: muted", wait(lambda: out(CARD)["muted"]))
    press("mute")
    check("…and back", wait(lambda: not out(CARD)["muted"]))

    # grouped: the knob moves every speaker of the zone
    other = next(zz for zz in api("/api/zones") if zz["id"] != z)
    other_out = other["outputs"][0]["id"]
    api(f"/api/zones/{z}/group", {"zones": [other["id"]]})
    wait(lambda: len(zone_of(CARD)["outputs"]) == 2)
    api(f"/api/outputs/{other_out}/volume", {"volume": 30})
    event(EV_REL, REL_DIAL, 2)
    check("grouped: the knob moves every speaker in the zone", wait(lambda: out(CARD)["volume"] == 62 and out(other_out)["volume"] == 34), (out(CARD)["volume"], out(other_out)["volume"]))
    api(f"/api/zones/{zone_of(CARD)['id']}/control", {"action": "stop"})
    api(f"/api/zones/{zone_of(CARD)['id']}/ungroup", {})

    # switched off in Hearth
    r = api("/api/bridges/pi/controls", {"enabled": False}, "PUT")
    check("switched off", r["controls"]["enabled"] is False, r["controls"])
    v = out(CARD)["volume"]
    event(EV_REL, REL_DIAL, 5)
    check("…the knob is noticed", wait(lambda: last_control().get("action") == "volume +10"), last_control())
    time.sleep(0.5)
    check("…but ignored", out(CARD)["volume"] == v, (v, out(CARD)["volume"]))
    api("/api/bridges/pi/controls", {"enabled": True}, "PUT")
    event(EV_REL, REL_DIAL, 1)
    check("switched on again: it works", wait(lambda: out(CARD)["volume"] == v + 2), out(CARD)["volume"])
    check("the bridge logs what it sends", "control: volume +1" in open(LOG).read())
finally:
    br.terminate()
    br.wait(5)
    os.close(fifo)

print(json.dumps({"failures": fail, "ok": ok}, separators=(",", ":")))
