"""Parity (bridge plan phase 6): every per-output and per-input feature works on a real
hearth-bridge card and input (virtual devices only, silent), next to a server output.

Mixed group with a server output; transfer; software volume and mute in the signal path; EQ;
ReplayGain; transport and device format in the signal path; calibration and sync offset;
an alarm on a bridge card with a bridge input as its source; renaming and changing the format
while playing (no interruption); a bridge restart: settings, volume and group come back.
"""
import json, os, subprocess, sys, time, urllib.request, urllib.error

B = os.environ.get("HEARTH_URL", "http://127.0.0.1:9350")
EP_PORT = int(os.environ.get("HEARTH_EP_PORT", "19358"))
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
WORK = sys.argv[1]
DEVICES = os.path.join(WORK, f"parity-devices-{os.getpid()}.json")
LOG = os.path.join(WORK, "logs", "parity-bridge.log")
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
    return next((z["id"] for z in api("/api/zones") if any(o["id"] == oid for o in z["outputs"])), None)


def zone(zid):
    return api(f"/api/zones/{zid}")


def branch(zid, oid):
    return next((b for b in ((zone(zid).get("signal_path") or {}).get("outputs") or []) if b["output_id"] == oid), None)


def step(steps, kind):
    return next((s for s in steps or [] if s["kind"] == kind), None)


def start_bridge():
    env = dict(os.environ, HEARTH_FAKE_DEVICES=DEVICES)
    return subprocess.Popen([ROOT + "/target/release/hearth-bridge", "--server", f"127.0.0.1:{EP_PORT}", "--name", "Loft", "--id", "loft", "--no-system-sound",
                             "--state", os.path.join(WORK, f"parity-state-{os.getpid()}.json")], env=env, stdout=open(LOG, "a"), stderr=subprocess.STDOUT)


open(LOG, "w").close()  # this run's bridge log only
with open(DEVICES, "w") as f:
    json.dump({"outputs": [{"id": "virtual-1", "name": "Loft DAC"}], "inputs": [{"id": "virtual-in-1", "name": "Loft line in", "rate": 48000, "channels": 2, "bits": 24}]}, f)
C, N, SRC = "br:loft:virtual-1", "null-1", "bi:loft:virtual-in-1"
flac = next(a for a in api("/api/albums") if a["title"] == "First Light")
br = start_bridge()
try:
    check("bridge card online", wait(lambda: output(C), 15))
    check("single card named after the bridge", output(C)["name"] == "Loft")

    # ---- mixed group with a server output, in sync
    zc, zn = zone_of(C), zone_of(N)
    api(f"/api/zones/{zn}/group", {"zones": [zc]})
    g = zone_of(C)
    check("grouped with a server output", g == zone_of(N))
    api(f"/api/zones/{g}/queue", {"album_id": flac["id"], "mode": "replace"})
    check("group plays on both", wait(lambda: branch(g, C) and branch(g, N) and zone(g)["state"] == "playing"))
    tr = step((branch(g, C) or {}).get("steps"), "transport")
    check("signal path: transport to the bridge", tr and "Hearth network stream" in tr["label"], tr)
    check("…lossless at full volume", (branch(g, C) or {}).get("quality") == "lossless", branch(g, C))
    h = wait(lambda: (lambda h: h if "sync_error_ms" in h else None)((branch(g, C) or {}).get("health") or {}), 8)
    check("health from the bridge card (in sync)", h and abs(h["sync_error_ms"]) < 2 and h["dropouts"] == 0, h)

    # ---- software volume, mute, EQ, ReplayGain on the bridge card
    api(f"/api/outputs/{C}/volume", {"volume": 60})
    v = wait(lambda: (lambda s: s if s and s["label"].startswith("Volume -") else None)(step((branch(g, C) or {}).get("steps"), "volume")))
    check("software volume shows in its path", v and v["quality"] == "high", v)
    api(f"/api/outputs/{C}/volume", {"muted": True})
    check("mute", wait(lambda: output(C)["muted"]))
    api(f"/api/outputs/{C}/volume", {"muted": False})
    call("PUT", f"/api/outputs/{C}/eq", {"enabled": True, "preamp_db": 0, "auto_preamp": False, "bands": [{"kind": "peak", "freq": 1000, "gain_db": 3, "q": 1}]})
    check("EQ on the bridge card", wait(lambda: output(C)["eq_active"] and step((branch(g, C) or {}).get("steps"), "eq")))
    call("PUT", "/api/settings/playback", {"replaygain": {"mode": "track", "preamp_db": 0}})
    tagged = next(a for a in api("/api/albums") if a["title"] == "Origin of Symmetry")  # has ReplayGain tags
    api(f"/api/zones/{g}/queue", {"album_id": tagged["id"], "mode": "replace"})
    check("ReplayGain in the group's path", wait(lambda: step((zone(g).get("signal_path") or {}).get("source"), "replaygain"), 8), (zone(g).get("signal_path") or {}).get("source"))
    call("PUT", "/api/settings/playback", {"replaygain": {"mode": "off", "preamp_db": 0}})

    # ---- rename and format change while playing: no interruption
    pos = zone(g)["position_ms"]
    call("PUT", "/api/bridges/loft", {"name": "Attic"})
    check("bridge renamed while playing: output follows", wait(lambda: output(C)["name"] == "Attic"))
    call("PUT", "/api/bridges/loft/devices/virtual-1", {"format": "flac"})
    tr = wait(lambda: (lambda s: s if s and "FLAC" in s["label"] else None)(step((branch(g, C) or {}).get("steps"), "transport")), 6)
    check("format switched to FLAC while playing", tr, step((branch(g, C) or {}).get("steps"), "transport"))
    time.sleep(1.5)
    z = zone(g)
    check("…kept playing without a reconnect", z["state"] == "playing" and z["position_ms"] > pos and open(LOG).read().count("card virtual-1 playing for the server") == 1, (z["state"], pos, z["position_ms"], open(LOG).read().count("playing for the server")))
    check("…every frame decoded", "undecodable" not in open(LOG).read())
    api(f"/api/zones/{g}/control", {"action": "stop"})

    # ---- sync offset, calibration
    api(f"/api/outputs/{C}/sync-offset", {"ms": 35})
    check("sync offset on the bridge card", output(C)["sync_offset_ms"] == 35)
    api(f"/api/zones/{g}/ungroup", {})
    zc = wait(lambda: (lambda z: z if z and z != zone_of(N) else None)(zone_of(C)))
    try:
        r = api(f"/api/outputs/{C}/calibration", {})
        check("calibration can start on the bridge card", isinstance(r, dict), r)
    except urllib.error.HTTPError as e:
        check("calibration can start on the bridge card", False, (e.code, e.read()[:200]))

    # ---- transfer from a server zone to the bridge card
    zn = zone_of(N)
    api(f"/api/zones/{zn}/queue", {"album_id": flac["id"], "mode": "replace"})
    wait(lambda: zone(zn)["state"] == "playing")
    api(f"/api/zones/{zn}/transfer", {"to": zc})
    check("transfer to the bridge card", wait(lambda: zone(zc)["state"] == "playing" and zone(zone_of(N))["state"] != "playing"), (zone(zc)["state"],))
    api(f"/api/zones/{zc}/control", {"action": "stop"})

    # ---- alarm: bridge card with the bridge's line in
    call("PUT", "/api/bridges/loft/devices/virtual-in-1", {"enabled": True})
    wait(lambda: any(i["id"] == SRC for i in api("/api/inputs")))
    a = api("/api/alarms", {"time": "06:30", "outputs": [C], "source": {"kind": "input", "id": SRC}, "volume": 20, "fade_s": 0, "enabled": False})
    aid = a["id"] if isinstance(a, dict) and "id" in a else next(x["id"] for x in api("/api/alarms") if x["outputs"] == [C])
    api(f"/api/alarms/{aid}/test", {})
    check("alarm plays the bridge's line in on its card", wait(lambda: zone(zone_of(C))["state"] == "playing" and zone(zone_of(C))["queue"][0]["source"] == "capture"))
    check("…at the alarm's volume", output(C)["volume"] == 20, output(C)["volume"])
    check("…recording the bridge input", next(i for i in api("/api/inputs") if i["id"] == SRC)["active"])
    api(f"/api/zones/{zone_of(C)}/control", {"action": "stop"})
    call("DELETE", f"/api/alarms/{aid}")

    # ---- group again, then the bridge restarts: everything comes back
    api(f"/api/outputs/{C}/volume", {"volume": 45})
    api(f"/api/zones/{zone_of(N)}/group", {"zones": [zone_of(C)]})
    wait(lambda: zone_of(C) == zone_of(N))
finally:
    br.terminate(); br.wait()

check("bridge stopped: card gone", wait(lambda: not output(C), 10))
br = start_bridge()
try:
    o = wait(lambda: output(C), 15)
    check("back: same name, format, EQ and sync offset", o and o["name"] == "Attic" and o["eq_active"] and o["sync_offset_ms"] == 35 and next(x for x in next(b for b in api("/api/bridges") if b["id"] == "loft")["outputs"])["format"] == "flac", o)
    check("…its software volume as before", o and o["volume"] == 45, o and o["volume"])
    check("…and back in its group", wait(lambda: zone_of(C) == zone_of(N), 5), (zone_of(C), zone_of(N)))
finally:
    br.terminate(); br.wait()

print(json.dumps({"ok": ok, "fail": fail}))
