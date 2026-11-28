"""USB serial passthrough (knob plan, phase 3): the real hearth-bridge (or the arm64 build under
qemu: HEARTH_BRIDGE_BIN) with fake serial devices on ptys (HEARTH_SERIAL_DEVICES), a test
plugin that declares one USB id, and the server's test routes (HEARTH_TEST_SERIAL=1), which act
as that plugin through the server's serial interface.

Checks: nothing is offered until the plugin is approved and on; then only the declared device
is; bytes go both ways unchanged (all 256 values); DTR/RTS reach the bridge; another plugin may
not open it; unplugging closes the port, plugging in brings it back; a flash (fake flasher)
reports progress and writes exactly the image; a device not declared can't be flashed;
switching the plugin off takes the device away; the bridge leaving takes its devices along.
Never touches a real serial device. argv: work dir."""
import base64, json, os, random, select, subprocess, sys, time, urllib.error, urllib.request

B = os.environ.get("HEARTH_URL", "http://127.0.0.1:9350")
EP_PORT = int(os.environ.get("HEARTH_EP_PORT", "19381"))
SLOW = int(os.environ.get("HEARTH_SLOW", "1"))
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
TMP = os.path.join(sys.argv[1], f"serial-{os.getpid()}")
os.makedirs(TMP, exist_ok=True)
LOG = os.path.join(sys.argv[1], "logs", "serialbridge-bridge.log")
BIN = os.environ.get("HEARTH_BRIDGE_BIN", ROOT + "/target/release/hearth-bridge")
PLUGIN = "sertest"
ok = fail = 0


def check(name, cond, info=""):
    global ok, fail
    ok, fail = (ok + 1, fail) if cond else (ok, fail + 1)
    print("PASS" if cond else "FAIL", name, "" if cond else info, flush=True)


def call(method, p, body=None, raw=None):
    data = raw if raw is not None else (json.dumps(body).encode() if body is not None else None)
    headers = {"content-type": "application/octet-stream" if raw is not None else "application/json"}
    r = urllib.request.Request(B + p, method=method, data=data, headers=headers)
    try:
        with urllib.request.urlopen(r, timeout=20 * SLOW) as res:
            return res.status, json.loads(res.read() or b"null")
    except urllib.error.HTTPError as e:
        return e.code, e.read().decode(errors="replace")


get = lambda p: call("GET", p)[1]


def wait(cond, timeout=15):
    end = time.time() + timeout * SLOW
    while time.time() < end:
        try:
            v = cond()
            if v:
                return v
        except Exception:
            pass
        time.sleep(0.1)
    return None


# ---- two fake devices on ptys: the declared one (303a:1001) and another (1a86:7523)
def pty():
    m, s = os.openpty()
    return m, s, os.ttyname(s)


knob_m, knob_s, knob_path = pty()
other_m, other_s, other_path = pty()
lines_log = os.path.join(TMP, "lines.log")
flash_out = os.path.join(TMP, "flashed.bin")
devices_file = os.path.join(TMP, "serial-devices.json")
KNOB = {"port": knob_path, "vid": "303a", "pid": "1001", "serial": "KNOB1", "product": "Fake knob", "lines_log": lines_log, "flash_out": flash_out}
OTHER = {"port": other_path, "vid": "1a86", "pid": "7523", "serial": "OTHER", "product": "Other adapter", "flash_out": os.path.join(TMP, "other.bin")}


def plug(*devs):
    tmp = devices_file + ".tmp"
    json.dump(list(devs), open(tmp, "w"))
    os.replace(tmp, devices_file)


plug(KNOB, OTHER)
audio = os.path.join(TMP, "audio.json")
json.dump({"outputs": [{"id": "virtual-1", "name": "DAC"}]}, open(audio, "w"))
env = dict(os.environ, HEARTH_FAKE_DEVICES=audio, HEARTH_SERIAL_DEVICES=devices_file, HEARTH_CD_DEVICES="")


def start_bridge():
    return subprocess.Popen([BIN, "--server", f"127.0.0.1:{EP_PORT}", "--name", "Pi", "--id", "pi", "--state", os.path.join(TMP, "state.json"), "--no-system-sound", "--no-inputs"],
                            env=env, stdout=open(LOG, "a"), stderr=subprocess.STDOUT)


def read_master(fd, n, timeout=5):
    out = b""
    end = time.time() + timeout * SLOW
    while len(out) < n and time.time() < end:
        r, _, _ = select.select([fd], [], [], 0.2)
        if r:
            out += os.read(fd, 65536)
    return out


def port_read(h, want, timeout=6):
    """What a port received, until `want` bytes (or closed/error)."""
    data, closed, error = b"", None, None
    end = time.time() + timeout * SLOW
    while len(data) < want and time.time() < end and not closed:
        st, r = call("GET", f"/api/serial/test/{h}/read?ms=500")
        if st != 200:
            break
        data += base64.b64decode(r["data"])
        closed, error = r["closed"], r["error"] or error
    return data, closed, error


def plugin_devices():
    return get(f"/api/serial/test/devices?plugin={PLUGIN}") or []


DEV = "pi/303a:1001:KNOB1"
br = start_bridge()
try:
    b = wait(lambda: next((x for x in get("/api/bridges") if x["id"] == "pi" and x.get("online")), None), 20)
    check("the bridge connects and offers serial passthrough", b and "serial" in b.get("features", []), b)

    # ---- not approved yet: nothing offered
    time.sleep(1.5 * SLOW)
    s = get("/api/serial")
    check("nothing is offered while the plugin is off", s and s["offer"] == [] and s["devices"] == [] and plugin_devices() == [], s)
    pl = next((p for p in get("/api/plugins")["plugins"] if p["id"] == PLUGIN), None)
    check("Settings → Plugins: the plugin names its USB device and asks for devices.serial",
          pl and pl["devices"]["serial"] == ["303a:1001"] and any(x["id"] == "devices.serial" for x in pl["permissions"]) and not pl["enabled"], pl)

    # ---- approved and on: only the declared device
    st, _ = call("PUT", f"/api/plugins/{PLUGIN}", {"approve": ["devices.serial"], "enabled": True})
    check("approving and switching the plugin on", st == 200, st)
    d = wait(lambda: plugin_devices() or None, 10)
    check("…the declared device appears, with what the bridge reports", d and len(d) == 1 and d[0]["id"] == DEV and d[0]["product"] == "Fake knob" and d[0]["bridge_name"] == "Pi" and d[0]["port"] == os.path.basename(knob_path), d)
    s = get("/api/serial")
    check("…the other device isn't offered at all", s["offer"] == ["303a:1001"] and [x["id"] for x in s["devices"]] == [DEV], s)
    pl = next(p for p in get("/api/plugins")["plugins"] if p["id"] == PLUGIN)
    check("…and Settings → Plugins lists it", pl["serial"] and [x["id"] for x in pl["serial"]["devices"]] == [DEV], pl.get("serial"))

    # ---- open, bytes both ways
    st, r = call("POST", "/api/serial/test/open", {"plugin": PLUGIN, "device": DEV, "baud": 115200})
    check("the plugin opens the device", st == 200 and r["handle"] > 0, (st, r))
    h = r["handle"] if st == 200 else 0
    every = bytes(range(256)) * 4
    call("POST", f"/api/serial/test/{h}/write", {"data": base64.b64encode(every).decode()})
    got = read_master(knob_m, len(every))
    check("bytes to the device arrive unchanged (all 256 values)", got == every, (len(got), got[:16]))
    back = bytes(random.Random(7).getrandbits(8) for _ in range(20000))
    os.write(knob_m, back)
    data, closed, _ = port_read(h, len(back))
    check("bytes from the device arrive unchanged (20 kB)", data == back and not closed, (len(data), closed))

    # ---- lines and speed
    call("POST", f"/api/serial/test/{h}/lines", {"dtr": False, "rts": True})
    call("POST", f"/api/serial/test/{h}/lines", {"dtr": True})
    check("DTR/RTS reach the bridge", wait(lambda: open(lines_log).read().splitlines() == ["dtr=0 rts=1", "dtr=1 rts=-"], 5), open(lines_log).read() if os.path.exists(lines_log) else None)
    st, _ = call("POST", f"/api/serial/test/{h}/baud", {"baud": 921600})
    _, _, err = port_read(h, 1, 1)
    check("a common speed is accepted", st == 200 and not err, err)
    call("POST", f"/api/serial/test/{h}/baud", {"baud": 12345})
    _, _, err = port_read(h, 1, 2)
    check("…an odd one is refused by the bridge", err and "speed" in err, err)

    # ---- who may open it
    st, r = call("POST", "/api/serial/test/open", {"plugin": "someone-else", "device": DEV})
    check("another plugin may not open it", st == 400 and "may not" in r, (st, r))
    st, r = call("POST", "/api/serial/test/open", {"plugin": PLUGIN, "device": DEV})
    check("it can't be opened twice", st == 400 and "open already" in r, (st, r))
    st, r = call("POST", "/api/serial/test/open", {"plugin": PLUGIN, "device": "pi/1a86:7523:OTHER"})
    check("a device that isn't declared can't be opened", st == 400, (st, r))

    # ---- unplug and plug in again
    plug(OTHER)
    data, closed, _ = port_read(h, 1 << 20, 6)
    check("unplugged: the port closes", closed == "unplugged", closed)
    check("…and the device is gone", wait(lambda: plugin_devices() == [], 5), plugin_devices())
    plug(KNOB, OTHER)
    check("plugged in again: it is back", wait(lambda: [x["id"] for x in plugin_devices()] == [DEV], 5), plugin_devices())
    st, r = call("POST", "/api/serial/test/open", {"plugin": PLUGIN, "device": DEV})
    h2 = r["handle"] if st == 200 else 0
    call("POST", f"/api/serial/test/{h2}/write", {"data": base64.b64encode(b"again\x00").decode()})
    check("…and opens again", st == 200 and read_master(knob_m, 6) == b"again\x00", (st, r))

    # ---- flash (the fake flasher writes the image to a file)
    image = bytes(random.Random(3).getrandbits(8) for _ in range(1_100_000))
    st, r = call("POST", f"/api/serial/test/flash?plugin={PLUGIN}&device={urllib.request.quote(DEV)}&offset=0", raw=image)
    check("a flash is accepted", st == 200 and r and r["state"] == "requested", (st, r))
    states, partial = set(), False
    end = time.time() + 30 * SLOW
    while time.time() < end:
        f = next((x for x in get("/api/serial")["flashes"] if x["device"] == DEV), None)
        if f:
            states.add(f["state"])
            partial |= f["state"] == "writing" and 0 < f["done"] < f["total"]
            if f["state"] in ("done", "failed"):
                break
        time.sleep(0.05)
    check("…it reports progress while writing", "writing" in states and partial, states)
    check("…and finishes", f and f["state"] == "done" and f["done"] == f["total"] == len(image), f)
    check("…the device got exactly the image", os.path.exists(flash_out) and open(flash_out, "rb").read() == image)
    _, closed, _ = port_read(h2, 1 << 20, 2)
    check("…the open port was closed for it", closed == "flashing", closed)
    pl = next(p for p in get("/api/plugins")["plugins"] if p["id"] == PLUGIN)
    check("…Settings → Plugins shows how it went", any(x["device"] == DEV and x["state"] == "done" for x in pl["serial"]["flashes"]), pl["serial"])
    st, r = call("POST", f"/api/serial/test/flash?plugin={PLUGIN}&device={urllib.request.quote('pi/1a86:7523:OTHER')}", raw=b"x" * 10)
    check("a device that isn't declared can't be flashed", st == 400 and not os.path.exists(OTHER["flash_out"]), (st, r))
    st, r = call("GET", "/serial/flash/0123456789abcdef.bin")
    check("images aren't served without their token", st == 404, st)

    # ---- the plugin switched off, the bridge gone
    st, r = call("POST", "/api/serial/test/open", {"plugin": PLUGIN, "device": DEV})
    h3 = r["handle"] if st == 200 else 0
    call("PUT", f"/api/plugins/{PLUGIN}", {"enabled": False})
    check("plugin off: nothing offered, its port closed", wait(lambda: get("/api/serial")["offer"] == [] and plugin_devices() == [], 5) and port_read(h3, 1 << 20, 3)[1], get("/api/serial"))
    call("PUT", f"/api/plugins/{PLUGIN}", {"enabled": True})
    check("on again: the device is back", wait(lambda: len(plugin_devices()) == 1, 8), plugin_devices())
finally:
    br.terminate()
    br.wait()
check("bridge gone: its devices go with it", wait(lambda: get("/api/serial")["devices"] == [], 10), get("/api/serial"))

print(json.dumps({"ok": ok, "fail": fail, "failures": fail}))
