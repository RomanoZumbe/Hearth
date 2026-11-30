"""Exclusive mode (Windows plan, phase 3), on fake cards only (silent): a card with an
exclusive mode offers the choice, others don't; switched on, the card opens in exclusive mode
and the signal path says "bit-perfect (exclusive)"; switched off, it's shared again. The same
for a real hearth-bridge's card: the choice is listed and the bridge reopens the card."""
import json, os, subprocess, sys, time, urllib.request, urllib.error

B = os.environ.get("HEARTH_URL", "http://127.0.0.1:9350")
EP_PORT = int(os.environ.get("HEARTH_EP_PORT", "19357"))
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
WORK = sys.argv[1]
LOG = os.path.join(WORK, "logs", "exclusive-bridge.log")
EXE = ".exe" if os.name == "nt" else ""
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


def status(method, path, body=None):
    try:
        call(method, path, body)
        return 200
    except urllib.error.HTTPError as e:
        return e.code


def wait(cond, timeout=8):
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


def output(oid):
    return next((o for o in api("/api/outputs") if o["id"] == oid), None)


def zone_of(oid):
    return next(z["id"] for z in api("/api/zones") if any(o["id"] == oid for o in z["outputs"]))


def mixer_step(zone):
    p = api(f"/api/zones/{zone}").get("signal_path") or {}
    for o in p.get("outputs", []):
        for s in o.get("steps", []):
            if s["kind"] == "mixer":
                return s["label"]
    return None


L1, L2 = "local:virtual-1", "local:virtual-2"
o, o2 = output(L1), output(L2)
check("a card with an exclusive mode offers it, off at first", o and o.get("exclusive") is False, o)
check("…a card without doesn't", o2 and "exclusive" not in o2, o2)
check("exclusive can't be switched on for a card without it", status("PUT", "/api/bridges/server/devices/virtual-2", {"exclusive": True}) == 400)
album = next(a for a in api("/api/albums") if a["title"] == "First Light")  # 16-bit FLAC
z1 = zone_of(L1)
api(f"/api/zones/{z1}/queue", {"album_id": album["id"], "mode": "replace"})
check("shared: the card plays as before", wait(lambda: mixer_step(z1) == "Virtual device"), mixer_step(z1))
api(f"/api/zones/{z1}/control", {"action": "stop"})
call("PUT", "/api/bridges/server/devices/virtual-1", {"exclusive": True})
check("switched on", output(L1)["exclusive"] is True)
listed = next(x for x in next(b for b in api("/api/bridges") if b["id"] == "server")["outputs"] if x["dev"] == "virtual-1")
check("…and listed for the server", listed.get("exclusive") is True, listed)
time.sleep(1)
api(f"/api/zones/{z1}/queue", {"album_id": album["id"], "mode": "replace"})
check("exclusive: bit-perfect in the signal path", wait(lambda: mixer_step(z1) == "bit-perfect (exclusive)"), mixer_step(z1))
api(f"/api/zones/{z1}/control", {"action": "stop"})
call("PUT", "/api/bridges/server/devices/virtual-1", {"exclusive": False})
time.sleep(1)
api(f"/api/zones/{z1}/queue", {"album_id": album["id"], "mode": "replace"})
check("switched off: shared again", wait(lambda: mixer_step(z1) == "Virtual device") and output(L1)["exclusive"] is False, mixer_step(z1))
api(f"/api/zones/{z1}/control", {"action": "stop"})

# ---- a real bridge's card
BDEV = os.path.join(WORK, f"exclusive-bridge-devices-{os.getpid()}.json")
with open(BDEV, "w") as f:
    json.dump({"outputs": [{"id": "virtual-b1", "name": "Exclusive DAC", "exclusive": True}, {"id": "virtual-b2", "name": "Plain DAC"}]}, f)
env = dict(os.environ, HEARTH_FAKE_DEVICES=BDEV)
br = subprocess.Popen([os.path.join(ROOT, "target", "release", "hearth-bridge" + EXE), "--server", f"127.0.0.1:{EP_PORT}", "--name", "Den", "--id", "den", "--no-system-sound", "--no-inputs",
                       "--state", os.path.join(WORK, f"exclusive-state-{os.getpid()}.json")], env=env, stdout=open(LOG, "w"), stderr=subprocess.STDOUT)
try:
    bridge = lambda: next((b for b in api("/api/bridges") if b["id"] == "den"), None)
    card = lambda dev: next((x for x in (bridge() or {"outputs": []})["outputs"] if x["dev"] == dev), None)
    c1 = wait(lambda: card("virtual-b1"), 12)
    check("bridge card with an exclusive mode: offered, off", c1 and c1.get("exclusive_available") is True and c1.get("exclusive") is False, c1)
    c2 = card("virtual-b2")
    check("…a card without: not offered", c2 and not c2.get("exclusive_available"), c2)
    check("…can't be switched on", status("PUT", "/api/bridges/den/devices/virtual-b2", {"exclusive": True}) == 400)
    call("PUT", "/api/bridges/den/devices/virtual-b1", {"enabled": True})
    call("PUT", "/api/bridges/den/devices/virtual-b1", {"exclusive": True})
    check("switched on for the bridge's card", wait(lambda: card("virtual-b1")["exclusive"] is True))
    check("…the bridge reopens it in exclusive mode", wait(lambda: "virtual-b1, exclusive" in open(LOG).read(), 10), open(LOG).read()[-600:])
finally:
    br.terminate()
    try:
        br.wait(5)
    except Exception:
        br.kill()

print(json.dumps({"ok": ok, "fail": fail}))
