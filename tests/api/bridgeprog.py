"""The real hearth-bridge program against the server, silently: virtual cards and a virtual
96 kHz/24-bit input from HEARTH_FAKE_DEVICES, fake system sound from HEARTH_CAPTURE_CMD.

Id from the state file (kept across restarts); both cards become outputs, group and stay in
sync; switching a card off/on and its format (FLAC) from the server; the audio input arrives
bit-exact through FLAC (checked by a Python endpoint asking for s24); system sound; hotplug by
rewriting the device file; --only-device restricts what is offered; settings survive a restart.
"""
import json, os, socket, struct, subprocess, sys, threading, time, urllib.request, urllib.error

B = os.environ.get("HEARTH_URL", "http://127.0.0.1:9350")
EP_PORT = int(os.environ.get("HEARTH_EP_PORT", "19355"))
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
WORK = sys.argv[1]
DEVICES = os.path.join(WORK, f"bridge-devices-{os.getpid()}.json")
STATE = os.path.join(WORK, f"bridge-state-{os.getpid()}.json")
LOG = os.path.join(WORK, "logs", "bridgeprog-bridge.log")
ok = fail = 0


def check(name, cond, info=""):
    global ok, fail
    ok, fail = (ok + 1, fail) if cond else (ok, fail + 1)
    print("PASS" if cond else "FAIL", name, "" if cond else info, flush=True)


def call(method, path, body=None):
    r = urllib.request.Request(B + path, method=method, data=json.dumps(body).encode() if body is not None else None, headers={"content-type": "application/json"})
    with urllib.request.urlopen(r, timeout=15) as res:
        t = res.read()
        return json.loads(t) if t else None


api = lambda path, body=None: call("POST" if body is not None else "GET", path, body)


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


def write_devices(outputs, inputs):
    with open(DEVICES + ".tmp", "w") as f:
        json.dump({"outputs": outputs, "inputs": inputs}, f)
    os.replace(DEVICES + ".tmp", DEVICES)


CARDS = [{"id": "virtual-1", "name": "Fake DAC 1"}, {"id": "virtual-2", "name": "Fake DAC 2"}]
LINE = {"id": "virtual-in-1", "name": "Fake line in", "rate": 96000, "channels": 2, "bits": 24}
TONE = "ffmpeg -loglevel quiet -re -f lavfi -i sine=frequency=440:sample_rate=48000 -ac 2 -f s16le -"


def start_bridge(*extra):
    env = dict(os.environ, HEARTH_FAKE_DEVICES=DEVICES, HEARTH_CAPTURE_CMD=TONE)
    env.pop("HEARTH_KEY", None)
    # HEARTH_BRIDGE_BIN: another build (the arm64 one under qemu-user, suite bridgearm64)
    binary = os.environ.get("HEARTH_BRIDGE_BIN", ROOT + "/target/release/hearth-bridge")
    return subprocess.Popen([binary, "--server", f"127.0.0.1:{EP_PORT}", "--name", "Den", "--state", STATE, *extra],
                            env=env, stdout=open(LOG, "a"), stderr=subprocess.STDOUT)


def bridges():
    return [b for b in api("/api/bridges") if not b["this_server"]]


def output(oid):
    return next((o for o in api("/api/outputs") if o["id"] == oid), None)


def zone_of(oid):
    return next(z["id"] for z in api("/api/zones") if any(o["id"] == oid for o in z["outputs"]))


class Endpoint:
    """Minimal HEP endpoint asking for s24 (as in tests/api/inputs.py)."""
    def __init__(self):
        self.sock = socket.create_connection(("127.0.0.1", EP_PORT))
        hello = {"protocol": 1, "id": "pyep", "name": "Py endpoint", "version": "test", "max_rate": 192000, "format": "s24"}
        self.send(1, json.dumps(hello).encode())
        self.configs, self.samples, self.lock = [], [], threading.Lock()
        threading.Thread(target=self.read, daemon=True).start()
        threading.Thread(target=self.tick, daemon=True).start()

    def send(self, ty, p=b""):
        self.sock.sendall(struct.pack("<IB", len(p) + 1, ty) + p)

    def tick(self):
        while True:
            try:
                self.send(3, struct.pack("<q", time.monotonic_ns()))
            except OSError:
                return
            time.sleep(1)

    def recv(self, n):
        b = b""
        while len(b) < n:
            c = self.sock.recv(n - len(b))
            if not c:
                raise EOFError
            b += c
        return b

    def read(self):
        try:
            while True:
                (n,) = struct.unpack("<I", self.recv(4))
                body = self.recv(n)
                ty, p = body[0], body[1:]
                if ty == 5:
                    self.configs.append(struct.unpack("<IH", p[:6]))
                elif ty == 13:
                    d = p[8:]
                    with self.lock:
                        self.samples.extend(int.from_bytes(d[i:i + 3], "little", signed=True) for i in range(0, len(d) - 2, 3))
        except (EOFError, OSError):
            pass

    def take(self):
        with self.lock:
            s, self.samples = self.samples, []
        return s


write_devices(CARDS, [LINE])
br = start_bridge()
try:
    b = wait(lambda: next(iter(bridges()), None) if bridges() and bridges()[0]["online"] and len(bridges()[0]["outputs"]) == 2 else None, 15)
    check("bridge connected with both cards and its inputs", b and b["name"] == "Den" and [i["dev"] for i in b["inputs"]] == ["system", "virtual-in-1"], b)
    bid = b["id"] if b else ""
    state = json.load(open(STATE)) if os.path.exists(STATE) else {}
    check("id generated and kept in the state file", bid and state.get("id") == bid and bid.startswith(os.uname().nodename.split(".")[0][:10]), (bid, state))
    C1, C2 = f"br:{bid}:virtual-1", f"br:{bid}:virtual-2"
    o1 = wait(lambda: output(C1))
    check("cards become outputs named after bridge and card", o1 and o1["name"] == "Den · Fake DAC 1" and wait(lambda: output(C2)), o1)

    # ---- two cards grouped: both play in sync
    z1, z2 = zone_of(C1), zone_of(C2)
    api(f"/api/zones/{z1}/group", {"zones": [z2]})
    album = api("/api/albums")[0]
    time.sleep(1)
    api(f"/api/zones/{z1}/queue", {"album_id": album["id"], "mode": "replace"})
    def branches():
        return ((api(f"/api/zones/{z1}").get("signal_path") or {}).get("outputs") or [])
    synced = wait(lambda: (lambda bs: bs if len(bs) == 2 and all("sync_error_ms" in (x.get("health") or {}) for x in bs) else None)(branches()), 12)
    check("grouped cards both play and report sync", synced, branches())
    if synced:
        errs = [abs(x["health"]["sync_error_ms"]) for x in synced]
        check("…in sync with the reference clock (< 2 ms each)", all(e < 2 for e in errs), errs)
        check("…no dropouts", all(x["health"]["dropouts"] == 0 for x in synced), [x["health"] for x in synced])
    z = api(f"/api/zones/{z1}")
    check("zone plays", z["state"] == "playing", z["state"])
    api(f"/api/zones/{z1}/control", {"action": "stop"})
    api(f"/api/zones/{z1}/ungroup", {})

    # ---- the server switches a card off and on, and sets FLAC
    call("PUT", f"/api/bridges/{bid}/devices/virtual-2", {"enabled": False})
    check("card off: output gone", wait(lambda: not output(C2)))
    check("…bridge logged it", wait(lambda: "card off: virtual-2" in open(LOG).read()))
    call("PUT", f"/api/bridges/{bid}/devices/virtual-1", {"format": "flac"})
    check("card 1 switches to FLAC while connected", wait(lambda: "card virtual-1: format flac" in open(LOG).read() and output(C1)))
    zc = wait(lambda: zone_of(C1))
    api(f"/api/zones/{zc}/queue", {"album_id": album["id"], "mode": "replace"})
    check("FLAC card plays", wait(lambda: (lambda z: z["state"] == "playing" and z["position_ms"] > 2000)(api(f"/api/zones/{zc}")), 10))
    api(f"/api/zones/{zc}/control", {"action": "stop"})
    check("…every frame decoded", "undecodable" not in open(LOG).read())

    # ---- audio input through FLAC, bit-exact
    call("PUT", f"/api/bridges/{bid}/devices/virtual-in-1", {"enabled": True})
    sid = f"bi:{bid}:virtual-in-1"
    check("input switched on: live input", wait(lambda: any(i["id"] == sid for i in api("/api/inputs"))))
    ep = Endpoint()
    ez = wait(lambda: zone_of("ep:pyep"))
    api(f"/api/zones/{ez}/input", {"id": sid})
    check("bridge sends it as FLAC", wait(lambda: "sending virtual-in-1 to the server (flac)" in open(LOG).read()))
    check("endpoint gets 96 kHz stereo", wait(lambda: (96000, 2) in ep.configs), ep.configs)
    time.sleep(1.5)
    ep.take()
    time.sleep(3)
    got = ep.take()
    breaks = sum(1 for a, c in zip(got, got[1:]) if (c + 125) % 251 != (a + 125 + 1) % 251)
    check("input arrives bit-exact through FLAC, contiguous", len(got) > 2 * 96000 * 2 and all(-125 <= v <= 125 for v in got) and breaks <= 2, f"{len(got)} samples, {breaks} breaks")
    api(f"/api/zones/{ez}/control", {"action": "stop"})
    check("stop: bridge stops sending", wait(lambda: "stopped sending virtual-in-1" in open(LOG).read()))

    # ---- system sound (fake tone)
    sys_id = f"bi:{bid}:system"
    si = next((i for i in api("/api/inputs") if i["id"] == sys_id), None)
    check("system sound offered, blocked on the bridge's cards", si and zone_of(C1) in si["blocked_zones"], si)
    api(f"/api/zones/{ez}/input", {"id": sys_id})
    check("system sound plays", wait(lambda: next(i for i in api("/api/inputs") if i["id"] == sys_id)["active"]) and wait(lambda: "sending system audio" in open(LOG).read()))
    api(f"/api/zones/{ez}/control", {"action": "stop"})
    check("…and stops (capture process ended)", wait(lambda: subprocess.run(["pgrep", "-f", "sine=frequency=440"], capture_output=True).returncode != 0, 8))

    # ---- hotplug: a card added, the input removed
    write_devices(CARDS + [{"id": "virtual-3", "name": "Fake DAC 3"}], [])
    check("card plugged in → output", wait(lambda: output(f"br:{bid}:virtual-3"), 12))
    check("input unplugged → gone", wait(lambda: not any(i["id"] == sid for i in api("/api/inputs")), 12))
    write_devices(CARDS, [LINE])
    check("card unplugged → output gone", wait(lambda: not output(f"br:{bid}:virtual-3"), 12))
finally:
    br.terminate(); br.wait()

check("bridge stopped: offline, outputs gone", wait(lambda: not bridges()[0]["online"] and not output(f"br:{bid}:virtual-1")))

# ---- restart: same id, settings kept; --only-device restricts
br = start_bridge("--only-device", "virtual-1", "--no-system-sound")
try:
    # online first, its cards a moment later (slow under emulation): wait for both
    b = wait(lambda: (lambda b: b if b["online"] and b["outputs"] else None)(bridges()[0]), 15)
    check("restart: same bridge (id from the state file)", b and b["id"] == bid and len(bridges()) == 1, bridges())
    check("--only-device: only that card, no system sound", b and [o["dev"] for o in b["outputs"]] == ["virtual-1"] and all(i["dev"] != "system" for i in b["inputs"]), b)
    o = wait(lambda: output(C1))
    check("a bridge with one card is named after the bridge", o and o["name"] == "Den", o)
    check("settings kept: FLAC format", b and b["outputs"][0]["format"] == "flac")
finally:
    br.terminate(); br.wait()

print(json.dumps({"ok": ok, "fail": fail}))
