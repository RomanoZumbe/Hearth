"""Hardware/system volume (fake mixers only, silent): the server's own card and a real
hearth-bridge card with a mixer use it for Hearth's volume; volume and mute reach the mixer;
changes made on the machine (writing the mixer file) come back to Hearth; the signal path
stays lossless below 100 %; the volume range maps onto the mixer; switching to software volume
leaves the mixer alone; cards without a mixer keep software volume."""
import json, os, subprocess, sys, time, urllib.request, urllib.error

B = os.environ.get("HEARTH_URL", "http://127.0.0.1:9350")
EP_PORT = int(os.environ.get("HEARTH_EP_PORT", "19356"))
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
WORK, SERVER_MIXER = sys.argv[1], sys.argv[2]
LOG = os.path.join(WORK, "logs", "volume-bridge.log")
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


def mixer(path):
    return json.load(open(path))


def knob(path, volume, muted=False):
    with open(path + ".tmp", "w") as f:
        json.dump({"volume": volume, "muted": muted}, f)
    os.replace(path + ".tmp", path)


def output(oid):
    return next((o for o in api("/api/outputs") if o["id"] == oid), None)


def zone_of(oid):
    return next(z["id"] for z in api("/api/zones") if any(o["id"] == oid for o in z["outputs"]))


# ---- the server's own card
L1, L2 = "local:virtual-1", "local:virtual-2"
o = output(L1)
check("server card with a mixer: uses it, starts at its level", o and o["volume_control"] == "test mixer" and o["device_volume"] and o["volume"] == 40, o)
o2 = output(L2)
check("card without a mixer: software volume", o2 and o2.get("volume_control") is None and not o2["device_volume"] and o2["volume"] == 100, o2)
api(f"/api/outputs/{L1}/volume", {"volume": 25})
check("Hearth's volume moves the mixer", wait(lambda: mixer(SERVER_MIXER)["volume"] == 25), mixer(SERVER_MIXER))
api(f"/api/outputs/{L1}/volume", {"muted": True})
check("…and mute", wait(lambda: mixer(SERVER_MIXER)["muted"] is True), mixer(SERVER_MIXER))
api(f"/api/outputs/{L1}/volume", {"muted": False})
wait(lambda: mixer(SERVER_MIXER)["muted"] is False)
knob(SERVER_MIXER, 60)
check("a change made on the machine comes back", wait(lambda: output(L1)["volume"] == 60 and not output(L1)["muted"]), output(L1))
check("…and shows in the zone", wait(lambda: next(x for x in api(f"/api/zones/{zone_of(L1)}")["outputs"] if x["id"] == L1)["volume"] == 60))
album = next(a for a in api("/api/albums") if a["title"] == "First Light")  # FLAC
z1 = zone_of(L1)
api(f"/api/zones/{z1}/queue", {"album_id": album["id"], "mode": "replace"})
p = wait(lambda: (lambda p: p if p and p["outputs"] else None)(api(f"/api/zones/{z1}").get("signal_path")))
vol = next((s for s in (p["outputs"][0]["steps"] if p else []) if s["kind"] == "volume"), None)
check("signal path: volume on the device, still lossless at 60 %", p and p["quality"] == "lossless" and vol and "on the device" in vol["label"] and "test mixer" in vol.get("detail", ""), p)
api(f"/api/zones/{z1}/control", {"action": "stop"})
check("no format/volume switch for a card without mixer", status("PUT", "/api/bridges/server/devices/virtual-2", {"device_volume": True}) == 400)
call("PUT", "/api/bridges/server/devices/virtual-1", {"device_volume": False})
o = output(L1)
check("switched to software volume: full scale, mixer untouched", o and not o["device_volume"] and o["volume"] == 100 and o["volume_control"] == "test mixer" and mixer(SERVER_MIXER)["volume"] == 60, o)
api(f"/api/outputs/{L1}/volume", {"volume": 30})
time.sleep(1.2)
check("…software volume doesn't touch the mixer", mixer(SERVER_MIXER)["volume"] == 60)
call("PUT", "/api/bridges/server/devices/virtual-1", {"device_volume": True})
check("back to the mixer: slider shows its level", wait(lambda: output(L1)["device_volume"] and output(L1)["volume"] == 60), output(L1))
check("choice listed for the server", next(x for x in next(b for b in api("/api/bridges") if b["id"] == "server")["outputs"] if x["dev"] == "virtual-1")["device_volume"] is True)

# ---- a real bridge's card
BDEV = os.path.join(WORK, f"volume-bridge-devices-{os.getpid()}.json")
BMIX = os.path.join(WORK, f"volume-bridge-mixer-{os.getpid()}.json")
knob(BMIX, 70)
with open(BDEV, "w") as f:
    json.dump({"outputs": [{"id": "virtual-b1", "name": "DAC with knob", "mixer": BMIX}, {"id": "virtual-b2", "name": "Plain DAC"}]}, f)
env = dict(os.environ, HEARTH_FAKE_DEVICES=BDEV)
br = subprocess.Popen([ROOT + "/target/release/hearth-bridge", "--server", f"127.0.0.1:{EP_PORT}", "--name", "Attic", "--id", "attic", "--no-system-sound", "--no-inputs",
                       "--state", os.path.join(WORK, f"volume-state-{os.getpid()}.json")], env=env, stdout=open(LOG, "w"), stderr=subprocess.STDOUT)
try:
    C1, C2 = "br:attic:virtual-b1", "br:attic:virtual-b2"
    o = wait(lambda: (lambda o: o if o and o["volume"] == 70 else None)(output(C1)), 12)
    check("bridge card with a mixer: uses it, at its level", o and o["volume_control"] == "test mixer" and o["device_volume"], output(C1))
    o2 = wait(lambda: output(C2))
    check("bridge card without: software volume", o2 and not o2["device_volume"] and o2.get("volume_control") is None, o2)
    check("…both stay synced Hearth outputs", o and o2 and o["synced"] and o2["synced"])
    api(f"/api/outputs/{C1}/volume", {"volume": 35})
    check("Hearth's volume reaches the bridge's mixer", wait(lambda: mixer(BMIX)["volume"] == 35), mixer(BMIX))
    api(f"/api/outputs/{C1}/volume", {"muted": True})
    check("…and mute", wait(lambda: mixer(BMIX)["muted"] is True))
    knob(BMIX, 50)
    check("knob turned on the bridge machine: Hearth follows", wait(lambda: output(C1)["volume"] == 50 and not output(C1)["muted"]), output(C1))
    call("POST", f"/api/outputs/{C1}/range", {"min": 20, "max": 80})
    api(f"/api/outputs/{C1}/volume", {"volume": 100})
    check("volume range maps onto the mixer (100 → 80)", wait(lambda: mixer(BMIX)["volume"] == 80), mixer(BMIX))
    call("POST", f"/api/outputs/{C1}/range", {"min": 0, "max": 100})
    r = call("PUT", "/api/bridges/attic/devices/virtual-b1", {"device_volume": False})
    check("bridge card switched to software volume", not next(x for x in r["outputs"] if x["dev"] == "virtual-b1")["device_volume"] and wait(lambda: not output(C1)["device_volume"]))
    level = mixer(BMIX)["volume"]
    api(f"/api/outputs/{C1}/volume", {"volume": 10})
    time.sleep(1.5)
    check("…the bridge leaves its mixer alone", mixer(BMIX)["volume"] == level, (mixer(BMIX), level))
    knob(BMIX, 33)
    time.sleep(1.5)
    check("…and no longer reports it", output(C1)["volume"] == 10, output(C1))
    call("PUT", "/api/bridges/attic/devices/virtual-b1", {"device_volume": True})
    check("back on: the bridge reports its level again", wait(lambda: output(C1)["device_volume"] and output(C1)["volume"] == 33, 6), output(C1))
    check("choice kept per card", next(x for x in next(b for b in api("/api/bridges") if b["id"] == "attic")["outputs"] if x["dev"] == "virtual-b1")["device_volume"] is True)
    check("no device volume for a card without mixer", status("PUT", "/api/bridges/attic/devices/virtual-b2", {"device_volume": True}) == 400)
finally:
    br.terminate(); br.wait()

print(json.dumps({"ok": ok, "fail": fail}))
