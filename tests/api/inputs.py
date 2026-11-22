"""Audio inputs on the server, silently: virtual devices from HEARTH_FAKE_DEVICES (a fake sound
card and fake inputs that produce an inaudible test pattern). Inputs are off until switched on;
a 96 kHz/24-bit input reaches a (Python) endpoint bit-exactly; it's recorded only while a zone
plays it; rename, switching off while playing, signal path, and hotplug of cards and inputs by
rewriting the device file."""
import json, os, socket, struct, sys, threading, time, urllib.request, urllib.error

B = os.environ.get("HEARTH_URL", "http://127.0.0.1:9350")
EP_PORT = int(os.environ.get("HEARTH_EP_PORT", "19353"))
DEVICES = sys.argv[1]
ok = fail = 0


def check(name, cond, info=""):
    global ok, fail
    ok, fail = (ok + 1, fail) if cond else (ok, fail + 1)
    print("PASS" if cond else "FAIL", name, "" if cond else info, flush=True)


def api(path, body=None):
    r = urllib.request.Request(B + path, data=json.dumps(body).encode() if body is not None else None, headers={"content-type": "application/json"})
    with urllib.request.urlopen(r, timeout=15) as res:
        t = res.read()
        return json.loads(t) if t else None


def status(path, body):
    try:
        api(path, body)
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


def write_devices(outputs, inputs):
    tmp = DEVICES + ".tmp"
    with open(tmp, "w") as f:
        json.dump({"outputs": outputs, "inputs": inputs}, f)
    os.replace(tmp, DEVICES)


class Endpoint:
    """A minimal HEP endpoint asking for s24: records Configure and every audio sample."""
    def __init__(self):
        self.sock = socket.create_connection(("127.0.0.1", EP_PORT))
        hello = {"protocol": 1, "id": "pyep", "name": "Py endpoint", "version": "test", "max_rate": 192000, "format": "s24"}
        self.send(1, json.dumps(hello).encode())
        self.configs, self.samples, self.lock = [], [], threading.Lock()
        threading.Thread(target=self.read, daemon=True).start()
        threading.Thread(target=self.tick, daemon=True).start()

    def send(self, ty, payload=b""):
        self.sock.sendall(struct.pack("<IB", len(payload) + 1, ty) + payload)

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
                elif ty == 7:
                    with self.lock:
                        self.samples.append(None)  # flush marker
                elif ty == 13:
                    data = p[8:]
                    vals = [int.from_bytes(data[i:i + 3], "little", signed=True) for i in range(0, len(data) - 2, 3)]
                    with self.lock:
                        self.samples.extend(vals)
        except (EOFError, OSError):
            pass

    def take(self):
        with self.lock:
            s, self.samples = self.samples, []
        return s


FAKE_OUT = [{"id": "virtual-1", "name": "Fake DAC"}]
LINE = {"id": "virtual-in-1", "name": "Fake line in", "rate": 96000, "channels": 2, "bits": 24}
MIC = {"id": "virtual-in-2", "name": "Fake mic", "rate": 48000, "channels": 1, "bits": 16, "drift_ppm": 500}

# ---- startup: devices from the fake list, inputs off
outs = api("/api/outputs")
check("fake sound card is an output", any(o["id"] == "local:virtual-1" and o["name"] == "Fake DAC" and o["kind"] == "local" for o in outs), [o["id"] for o in outs])
check("no real sound cards", all(not o["id"].startswith("local:alsa") for o in outs))
check("inputs are off by default: not live inputs", not [i for i in api("/api/inputs") if i["id"].startswith("in:")])
every = {i["id"]: i for i in api("/api/inputs?all=true")}
line = every.get("in:virtual-in-1")
check("?all=true lists them, switched off", line and not line["enabled"] and line["own"] and "in:virtual-in-2" in every, list(every))
check("…with their native format", line and (line["kind"], line["rate"], line["channels"], line["bits"]) == ("input", 96000, 2, 24), line)
check("…mono mic too", every.get("in:virtual-in-2", {}).get("channels") == 1)

ep = Endpoint()
check("endpoint connected", wait(lambda: any(o["id"] == "ep:pyep" for o in api("/api/outputs"))))
zone = wait(lambda: next(z["id"] for z in api("/api/zones") if any(o["id"] == "ep:pyep" for o in z["outputs"])))
check("an input that is off can't be played", status(f"/api/zones/{zone}/input", {"id": "in:virtual-in-1"}) == 404)

# ---- switch on and play: bit-exact
r = api("/api/inputs/in:virtual-in-1/enabled", {"enabled": True})
check("switched on", r["enabled"] and r["name"] == "Fake line in")
live = next((i for i in api("/api/inputs") if i["id"] == "in:virtual-in-1"), None)
check("now a live input, not recording yet", live and live["enabled"] and not live["active"] and live["blocked_zones"] == [], live)
api(f"/api/zones/{zone}/input", {"id": "in:virtual-in-1"})
check("recording while a zone plays it", wait(lambda: next(i for i in api("/api/inputs") if i["id"] == "in:virtual-in-1")["active"]))
check("endpoint configured at 96 kHz stereo", wait(lambda: (96000, 2) in ep.configs), ep.configs)
time.sleep(1.5)
ep.take()  # skip the start (a fade-in may shape the first samples)
time.sleep(3)
got = [v for v in ep.take() if v is not None]
check("about 3 s of audio arrived", 2.3 * 96000 * 2 < len(got) < 4 * 96000 * 2, len(got))
# The pattern: interleaved sample n is (n % 251) - 125, in 24-bit steps.
in_pattern = all(-125 <= v <= 125 for v in got)
breaks = sum(1 for a, b in zip(got, got[1:]) if (b + 125) % 251 != (a + 125 + 1) % 251)
check("every sample is the input's own value (bit-exact, 24-bit)", in_pattern and got, (min(got, default=0), max(got, default=0)))
check("contiguous: no lost or repeated samples", breaks <= 2, f"{breaks} breaks")
z = api(f"/api/zones/{zone}")
src = (z.get("signal_path") or {}).get("source", [{}])[0]
check("signal path: audio input, lossless, native format", src.get("label") == "Audio input" and src.get("quality") == "lossless" and "96 kHz · 24-bit" in src.get("detail", ""), src)
check("queue item names the input", z["queue"][0]["title"] == "Fake line in" and z["queue"][0]["source"] == "capture", z["queue"][:1])

# ---- stop: the device is closed
api(f"/api/zones/{zone}/control", {"action": "stop"})
check("not recording after stop", wait(lambda: not next(i for i in api("/api/inputs") if i["id"] == "in:virtual-in-1")["active"], 5))

# ---- rename
r = api("/api/inputs/in:virtual-in-1/name", {"name": "Turntable"})
check("rename", r["name"] == "Turntable" and r["device_name"] == "Fake line in")
check("…shown in live inputs", wait(lambda: next(i for i in api("/api/inputs") if i["id"] == "in:virtual-in-1")["name"] == "Turntable"))
check("unknown input → 404", status("/api/inputs/in:nope/name", {"name": "x"}) == 404)

# ---- switching off while playing stops the recording and the zone
api(f"/api/zones/{zone}/input", {"id": "in:virtual-in-1"})
wait(lambda: next(i for i in api("/api/inputs") if i["id"] == "in:virtual-in-1")["active"])
api("/api/inputs/in:virtual-in-1/enabled", {"enabled": False})
check("off: gone from live inputs", not any(i["id"] == "in:virtual-in-1" for i in api("/api/inputs")))
check("off: the zone stops", wait(lambda: api(f"/api/zones/{zone}")["state"] != "playing", 25), api(f"/api/zones/{zone}")["state"])
check("off: choice and name kept", (lambda e: e and not e["enabled"] and e["name"] == "Turntable")(next((i for i in api("/api/inputs?all=true") if i["id"] == "in:virtual-in-1"), None)))

# ---- a mono 48 kHz mic whose clock runs fast plays too
api("/api/inputs/in:virtual-in-2/enabled", {"enabled": True})
ep.configs.clear()
api(f"/api/zones/{zone}/input", {"id": "in:virtual-in-2"})
check("mono mic: endpoint configured 48 kHz mono", wait(lambda: (48000, 1) in ep.configs), ep.configs)
api(f"/api/zones/{zone}/control", {"action": "stop"})

# ---- hotplug: a second card appears, the mic is unplugged, the first card goes away
write_devices(FAKE_OUT + [{"id": "virtual-2", "name": "USB DAC"}], [LINE])
check("card plugged in → output", wait(lambda: any(o["id"] == "local:virtual-2" for o in api("/api/outputs")), 10))
check("…with its own zone", wait(lambda: any(any(o["id"] == "local:virtual-2" for o in z["outputs"]) for z in api("/api/zones"))))
check("mic unplugged → gone everywhere", wait(lambda: not any(i["id"] == "in:virtual-in-2" for i in api("/api/inputs?all=true")), 10))
write_devices([{"id": "virtual-2", "name": "USB DAC"}], [LINE, MIC])
check("card removed → output gone", wait(lambda: not any(o["id"] == "local:virtual-1" for o in api("/api/outputs")), 10))
check("mic back → switched on again (choice remembered)", wait(lambda: any(i["id"] == "in:virtual-in-2" for i in api("/api/inputs")), 10))

print(json.dumps({"ok": ok, "fail": fail}))
