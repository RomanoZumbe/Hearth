"""The rotary knob plugin (knob plan, phase 4), end to end: the real knob plugin (WASM, from
plugins/knob) on a test server, the real hearth-bridge with a fake knob on a pty
(HEARTH_SERIAL_DEVICES, USB id 303a:1001), and this script playing the knob: it speaks the
knob protocol with tools/knob/knobctl.py's framing (COBS + CRC16), the same as the firmware.

Checks: nothing happens until the plugin is approved and on; then the plugin opens the knob
through the bridge and says hello; the knob's hello is answered with its settings and the
state of its bridge's zone; playing an album sends the title and a cover (or "no cover");
a turn changes the zone's volume (on the bridge's silent fake device) and is acknowledged with
its seq, within 0–100; a press pauses; the menu (long press) opens, a favourite album chosen
there plays on the zone; levels come while it plays; keep-alive pings keep the knob awake;
kiosk mode (phase 5; the bridge has a screen): the menu offers "Drive the screen", the knob
gets its kiosk face, turns, presses and long presses become messages to that screen's web part
(plugin_message on /api/ws) instead of volume and playback, a double press ends it;
switching the plugin off closes the port. Never touches a real serial device or speaker.
argv: work dir."""
import json, os, select, subprocess, sys, time, urllib.error, urllib.request

B = os.environ.get("HEARTH_URL", "http://127.0.0.1:9350")
EP_PORT = int(os.environ.get("HEARTH_EP_PORT", "19389"))
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
sys.path.insert(0, os.path.join(ROOT, "tools", "knob"))
import knobctl  # noqa: E402

TMP = os.path.join(sys.argv[1], f"knob-{os.getpid()}")
os.makedirs(TMP, exist_ok=True)
LOG = os.path.join(sys.argv[1], "logs", "knob-bridge.log")
BIN = os.environ.get("HEARTH_BRIDGE_BIN", ROOT + "/target/release/hearth-bridge")
ok = fail = 0


def check(name, cond, info=""):
    global ok, fail
    ok, fail = (ok + 1, fail) if cond else (ok, fail + 1)
    print("PASS" if cond else "FAIL", name, "" if cond else info, flush=True)


def call(method, p, body=None):
    data = json.dumps(body).encode() if body is not None else None
    r = urllib.request.Request(B + p, method=method, data=data, headers={"content-type": "application/json"})
    try:
        with urllib.request.urlopen(r, timeout=20) as res:
            return res.status, json.loads(res.read() or b"null")
    except urllib.error.HTTPError as e:
        return e.code, e.read().decode(errors="replace")


get = lambda p: call("GET", p)[1]


def wait(cond, timeout=15):
    end = time.time() + timeout
    while time.time() < end:
        try:
            v = cond()
            if v:
                return v
        except Exception:
            pass
        time.sleep(0.1)
    return None


# ---- the fake knob: a pty the bridge opens as the USB device; we are the knob's side
m, s = os.openpty()
port = os.ttyname(s)
devices_file = os.path.join(TMP, "serial-devices.json")
json.dump([{"port": port, "vid": "303a", "pid": "1001", "serial": "KNOB1", "product": "Fake CrowPanel knob"}], open(devices_file, "w"))
audio = os.path.join(TMP, "audio.json")
json.dump({"outputs": [{"id": "virtual-1", "name": "DAC"}]}, open(audio, "w"))
env = dict(os.environ, HEARTH_FAKE_DEVICES=audio, HEARTH_SERIAL_DEVICES=devices_file, HEARTH_CD_DEVICES="")
DEV = "pi/303a:1001:KNOB1"


class Knob:
    """The knob's side of the protocol."""

    def __init__(self, fd):
        self.fd, self.rx, self.got, self.seq = fd, knobctl.Receiver(), [], 0

    def pump(self, t=0.2):
        end = time.time() + t
        while time.time() < end:
            r, _, _ = select.select([self.fd], [], [], 0.05)
            if r:
                try:
                    data = os.read(self.fd, 65536)
                except OSError:
                    return
                for kind, payload in self.rx.feed(data):
                    if kind == knobctl.MSG:
                        self.got.append(json.loads(payload))
                    elif kind == knobctl.BLOB:
                        self.got.append({"t": "_blob", "len": len(payload)})

    def send(self, msg):
        os.write(self.fd, knobctl.encode(knobctl.MSG, json.dumps(msg).encode()))

    def wait_for(self, pred, timeout=10):
        end = time.time() + timeout
        seen = 0
        while time.time() < end:
            self.pump(0.2)
            for msg in self.got[seen:]:
                if pred(msg):
                    return msg
            seen = len(self.got)
        return None

    def mark(self):
        self.got.clear()


knob = Knob(m)


class Events:
    """The server's event stream (/api/ws), read in the background: just enough WebSocket
    (the server's frames are unmasked) to see the plugin's messages to its web part."""

    def __init__(self):
        import socket, threading
        host, p = B.split("//")[1].split(":")
        self.s = socket.create_connection((host, int(p)), timeout=10)
        self.s.sendall(("GET /api/ws HTTP/1.1\r\nHost: x\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n"
                        "Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n").encode())
        head = b""
        while b"\r\n\r\n" not in head:
            head += self.s.recv(1)
        self.got, self.buf = [], b""
        threading.Thread(target=self.run, daemon=True).start()

    def take(self, n):
        while len(self.buf) < n:
            chunk = self.s.recv(65536)
            if not chunk:
                raise EOFError
            self.buf += chunk
        out, self.buf = self.buf[:n], self.buf[n:]
        return out

    def run(self):
        self.s.settimeout(None)
        try:
            while True:
                b0, b1 = self.take(2)
                n = b1 & 0x7F
                if n == 126:
                    n = int.from_bytes(self.take(2), "big")
                elif n == 127:
                    n = int.from_bytes(self.take(8), "big")
                payload = self.take(n)
                if b0 & 0x0F == 1:
                    try:
                        self.got.append(json.loads(payload))
                    except ValueError:
                        pass
        except (EOFError, OSError):
            pass

    def wait_for(self, pred, timeout=10):
        end = time.time() + timeout
        while time.time() < end:
            for e in list(self.got):
                if pred(e):
                    self.got.remove(e)
                    return e
            time.sleep(0.05)
        return None


def kiosk_msg(op):
    return lambda e: e.get("type") == "plugin_message" and e.get("plugin") == "knob" and e["data"].get("kind") == "kiosk" and e["data"].get("op") == op and e["data"].get("bridge") == "pi"


def zone_of(output):
    return next((z for z in get("/api/zones") if any(o["id"] == output for o in z["outputs"])), None)


br = subprocess.Popen([BIN, "--server", f"127.0.0.1:{EP_PORT}", "--name", "Pi", "--id", "pi", "--state", os.path.join(TMP, "state.json"), "--no-system-sound", "--no-inputs",
                       # a screen shows Hearth here (the Pi's kiosk): the knob can drive it
                       "--display-file", os.path.join(TMP, "screen.json")],
                      env=env, stdout=open(LOG, "a"), stderr=subprocess.STDOUT)
try:
    b = wait(lambda: next((x for x in get("/api/bridges") if x["id"] == "pi" and x.get("online")), None), 20)
    check("the bridge connects with serial passthrough", b and "serial" in b.get("features", []), b)
    OUT = "br:pi:virtual-1"
    z = wait(lambda: zone_of(OUT), 10)
    check("its fake sound card is a zone", z is not None)

    pl = next((p for p in get("/api/plugins")["plugins"] if p["id"] == "knob"), None)
    check("the knob plugin is installed, off, and names its USB device", pl and not pl["enabled"] and pl["devices"]["serial"] == ["303a:1001"], pl)
    knob.pump(3)
    check("…nothing reaches the knob while it's off", knob.got == [], knob.got[:3])

    perms = [p["id"] for p in pl["permissions"]]
    st, r = call("PUT", "/api/plugins/knob", {"approve": perms, "enabled": True})
    check("approving its permissions and switching it on", st == 200, (st, r))
    hello = knob.wait_for(lambda x: x.get("t") == "hello", 15)
    check("the plugin opens the knob through the bridge and says hello", hello is not None, knob.got[:5])
    knob.mark()
    knob.send({"t": "hello", "proto": 1, "fw": "0.2.0", "id": "44bd8d71d078", "board": "crowpanel-1.46", "w": 360, "h": 360})
    sett = knob.wait_for(lambda x: x.get("t") == "settings")
    check("…the knob's hello gets its display settings", sett and sett.get("rest") == "now" and sett.get("brightness") == 80 and sett.get("led") == "accent", sett)
    state = knob.wait_for(lambda x: x.get("t") == "state" and "zone" in x)
    z = zone_of(OUT)
    check("…and the state of its bridge's zone (name, volume, not playing)", state and state["zone"] == z["name"] and state["volume"] == round(sum(o["volume"] for o in z["outputs"]) / len(z["outputs"])) and state["playing"] is False, (state, z["name"]))
    pl = next(p for p in get("/api/plugins")["plugins"] if p["id"] == "knob")
    check("Settings → Plugins: its backend runs and the knob is in use", pl.get("backend_status", {}).get("running") and pl["serial"]["devices"] and pl["serial"]["devices"][0].get("open_by") == "knob", (pl.get("backend_status"), pl.get("serial")))

    # ---- what plays
    albums = get("/api/albums")
    album = albums[0]
    knob.mark()
    call("POST", f"/api/zones/{z['id']}/queue", {"album_id": album["id"], "mode": "replace"})
    st = knob.wait_for(lambda x: x.get("t") == "state" and x.get("playing") is True and x.get("title"), 15)
    check("playing an album: the knob gets playing, title and album", st and st.get("album") == album["title"], st)
    cover = knob.wait_for(lambda x: x.get("t") == "cover", 5)
    check("…and its cover (150×150 RGB565 in chunks) or no cover", cover and (cover.get("none") or (cover["w"] == 150 and cover["fmt"] == "rgb565le")), cover)
    if cover and not cover.get("none"):
        check("…the cover's chunks follow (45000 bytes)", knob.wait_for(lambda x: x.get("t") == "_blob", 5) is not None)
    lv = knob.wait_for(lambda x: x.get("t") == "levels", 8)
    check("levels for the VU meter come while it plays", lv and len(lv["l"]) == 2 and len(lv["r"]) == 2, lv)

    # ---- a turn
    z = zone_of(OUT)
    v0 = z["outputs"][0]["volume"]
    knob.mark()
    knob.send({"t": "turn", "steps": 2, "speed": 1, "seq": 1})
    st = knob.wait_for(lambda x: x.get("t") == "state" and x.get("ack") == 1)
    want = min(100, v0 + 4)
    check("a turn (2 clicks, step 2): the zone's volume goes up by 4, acknowledged with its seq", st and st["volume"] == want and wait(lambda: zone_of(OUT)["outputs"][0]["volume"] == want, 5), (v0, st, zone_of(OUT)["outputs"][0]["volume"]))
    knob.send({"t": "turn", "steps": 50, "speed": 30, "seq": 2})
    st = knob.wait_for(lambda x: x.get("t") == "state" and x.get("ack") == 2)
    check("a fast turn takes bigger steps but at most 10 at once", st and st["volume"] == min(100, want + 10), st)
    call("POST", f"/api/zones/{zone_of(OUT)['id']}/control", {"action": "volume", "volume": 98})
    knob.send({"t": "turn", "steps": 3, "speed": 1, "seq": 3})
    st = knob.wait_for(lambda x: x.get("t") == "state" and x.get("ack") == 3)
    check("…never above 100", st and st["volume"] == 100, st)
    call("POST", f"/api/zones/{zone_of(OUT)['id']}/control", {"action": "volume", "volume": 30})

    # ---- keep-alive
    knob.mark()
    check("keep-alive pings keep the knob awake", knob.wait_for(lambda x: x.get("t") == "ping", 6) is not None)

    # ---- press
    knob.send({"t": "press"})
    check("a press pauses the zone", wait(lambda: zone_of(OUT)["state"] == "paused", 8), zone_of(OUT)["state"])
    st = knob.wait_for(lambda x: x.get("t") == "state" and x.get("playing") is False, 5)
    check("…and the knob hears it", st is not None)

    # ---- the menu: a favourite album
    other = albums[1] if len(albums) > 1 else albums[0]
    call("POST", "/api/favorites", {"kind": "album", "id": other["id"]})
    knob.mark()
    knob.send({"t": "long_press"})
    menu = knob.wait_for(lambda x: x.get("t") == "menu" and x.get("items"))
    ids = [i["id"] for i in menu["items"]] if menu else []
    check("a long press opens the menu", menu and {"playpause", "next", "zones", "favs", "pls", "radio", "inputs"} <= set(ids), ids)
    knob.send({"t": "menu_select", "id": "favs", "index": ids.index("favs") if "favs" in ids else 0})
    favs = knob.wait_for(lambda x: x.get("t") == "menu" and x.get("title") == "Favourites")
    fav_ids = [i["id"] for i in favs["items"]] if favs else []
    check("…favourite albums as a submenu, with a way back", favs and fav_ids[0] == "back" and f"album:{other['id']}" in fav_ids, fav_ids)
    knob.send({"t": "menu_select", "id": f"album:{other['id']}", "index": 1})
    closed = knob.wait_for(lambda x: x.get("t") == "menu" and x.get("close"))
    # The knob acts as a device (the users' rules): by default they may not replace what plays,
    # so the album goes next in the queue. (The test albums are seconds long: what counts is
    # that it was put on the zone.)
    check("choosing one closes the menu and puts it on the zone (next, as users may not replace what plays)",
          closed and wait(lambda: any(q.get("album_id") == other["id"] for q in zone_of(OUT).get("queue", [])) or (zone_of(OUT).get("now_playing") or {}).get("album_id") == other["id"], 10),
          [q.get("album_id") for q in zone_of(OUT).get("queue", [])])
    knob.send({"t": "long_press"})
    knob.wait_for(lambda x: x.get("t") == "menu" and x.get("items"))
    knob.mark()
    knob.send({"t": "menu_back"})
    check("menu back closes the main menu", knob.wait_for(lambda x: x.get("t") == "menu" and x.get("close")) is not None)
    call("POST", f"/api/zones/{zone_of(OUT)['id']}/control", {"action": "stop"})

    # ---- kiosk mode (knob plan, phase 5): the knob drives its bridge's screen
    ev = Events()
    knob.mark()
    knob.send({"t": "long_press"})
    menu = knob.wait_for(lambda x: x.get("t") == "menu" and x.get("items"))
    ids = [i["id"] for i in menu["items"]] if menu else []
    check("kiosk: the menu offers driving the screen (its bridge has one)", "kiosk" in ids, ids)
    knob.send({"t": "menu_select", "id": "kiosk", "index": ids.index("kiosk") if "kiosk" in ids else 0})
    st = knob.wait_for(lambda x: x.get("t") == "state" and x.get("mode") == "kiosk")
    check("…the knob switches to its kiosk face", st is not None, knob.got[-4:])
    check("…and the screen of its bridge is told to start", ev.wait_for(kiosk_msg("start")) is not None, ev.got[-3:])
    v0 = zone_of(OUT)["outputs"][0]["volume"]
    knob.send({"t": "turn", "steps": 2, "speed": 1, "seq": 9})
    mv = ev.wait_for(kiosk_msg("move"))
    check("kiosk: a turn moves the focus (2 items) instead of the volume", mv and mv["data"]["steps"] == 2 and zone_of(OUT)["outputs"][0]["volume"] == v0, (mv, v0, zone_of(OUT)["outputs"][0]["volume"]))
    state0 = zone_of(OUT)["state"]
    knob.send({"t": "press"})
    check("kiosk: a press opens what has the focus (playback untouched)", ev.wait_for(kiosk_msg("activate")) is not None and zone_of(OUT)["state"] == state0)
    knob.mark()
    knob.send({"t": "long_press"})
    check("kiosk: a long press goes back (no menu on the knob)", ev.wait_for(kiosk_msg("back")) is not None and knob.wait_for(lambda x: x.get("t") == "menu" and x.get("items"), 1) is None)
    knob.mark()
    knob.send({"t": "double_press"})
    check("kiosk: a double press leaves: the screen is told to stop", ev.wait_for(kiosk_msg("stop")) is not None)
    check("…and the knob shows its normal faces again", knob.wait_for(lambda x: x.get("t") == "state" and x.get("mode") == "normal") is not None)
    knob.send({"t": "turn", "steps": 1, "speed": 1, "seq": 10})
    st = knob.wait_for(lambda x: x.get("t") == "state" and x.get("ack") == 10)
    check("…turns change the volume again", st and st["volume"] == min(100, v0 + 2), (st, v0))

    # ---- firmware updates go through the plugin's admin-only route, never through storage
    code, _ = call("PUT", "/api/plugins/knob/storage/shared/flash_request", {"device": "x", "at": 1})
    time.sleep(3)
    check("a flash_request in shared storage no longer starts anything", not get("/api/serial").get("flashes"), get("/api/serial"))
    code, body = call("POST", "/api/plugins/knob/r/flash", {"device": "no-such-knob"})
    check("the flash route answers for an unknown knob with 404", code == 404, (code, body))
    code, body = call("POST", "/api/plugins/knob/r/flash", {})
    check("…without a device with 400", code == 400, (code, body))
    code, body = call("GET", "/api/plugins/knob/r/other")
    check("…and other paths with 404", code == 404, (code, body))
    check("the manifest keeps its routes for admins", any(p["id"] == "knob" and p.get("routes") == "admin" for p in get("/api/plugins")["plugins"]), [p.get("routes") for p in get("/api/plugins")["plugins"]])

    # ---- off
    call("PUT", "/api/plugins/knob", {"enabled": False})
    check("switching the plugin off closes the knob's port", wait(lambda: not any(d.get("open_by") for d in get("/api/serial")["devices"]), 10) is not None or get("/api/serial")["devices"] == [], get("/api/serial"))
finally:
    br.terminate()
    br.wait()
print(json.dumps({"ok": ok, "fail": fail}))
