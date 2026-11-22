"""Bridges on the server (phase 3), with a fake bridge in Python (tests/fakes/fake_bridge.py):
devices registered, cards become outputs and follow the server's settings (on/off, names,
format), inputs become live inputs (system sound on, audio inputs off until switched on) and
arrive bit-exact, the loop rule for a bridge's system sound, refusals (bad key, card of an
unknown bridge, card switched off, reserved id, bad input index), reconnecting keeps the
settings, and forgetting a bridge."""
import json, os, socket, struct, sys, time, urllib.request, urllib.error

sys.path.insert(0, os.path.join(os.path.dirname(__file__), "..", "fakes"))
from fake_bridge import FakeBridge, frame, read_frame  # noqa: E402

B = os.environ.get("HEARTH_URL", "http://127.0.0.1:9350")
EP_PORT = int(os.environ.get("HEARTH_EP_PORT", "19354"))
KEY = os.environ.get("HEARTH_TEST_KEY", "")
AUTH = {"authorization": f"Bearer {KEY}"} if KEY else {}
ok = fail = 0


def check(name, cond, info=""):
    global ok, fail
    ok, fail = (ok + 1, fail) if cond else (ok, fail + 1)
    print("PASS" if cond else "FAIL", name, "" if cond else info, flush=True)


def call(method, path, body=None):
    r = urllib.request.Request(B + path, method=method, data=json.dumps(body).encode() if body is not None else None, headers={"content-type": "application/json", **AUTH})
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


def bridge(id="kitchen"):
    return next((b for b in api("/api/bridges") if b["id"] == id), None)


def output(oid):
    return next((o for o in api("/api/outputs") if o["id"] == oid), None)


def zone_of(oid):
    return next(z["id"] for z in api("/api/zones") if any(o["id"] == oid for o in z["outputs"]))


def refused(hello):
    """Send a Hello on a fresh connection; True if the server closes it without a Welcome."""
    s = socket.create_connection(("127.0.0.1", EP_PORT))
    s.settimeout(5)
    s.sendall(frame(1, json.dumps(hello).encode()))
    try:
        ty, _ = read_frame(s)
        return ty != 2
    except (EOFError, OSError):
        return True
    finally:
        s.close()


OUTS = [{"dev": "virtual-1", "name": "USB DAC", "max_rate": 192000}, {"dev": "virtual-2", "name": "HDMI", "max_rate": 48000}]
INS = [{"dev": "system", "name": "System sound", "kind": "system", "rate": 48000, "channels": 2, "bits": 16},
       {"dev": "line-in", "name": "Line in", "kind": "input", "rate": 96000, "channels": 2, "bits": 24}]
C1, C2 = "br:kitchen:virtual-1", "br:kitchen:virtual-2"

# ---- refusals before anything else
check("bridge with the wrong key refused", refused({"protocol": 1, "id": "evil", "name": "Evil", "version": "1", "kind": "bridge", "key": "wrong"}))
check("bridge id 'server' refused", refused({"protocol": 1, "id": "server", "name": "S", "version": "1", "kind": "bridge", "key": KEY}))
check("card of an unknown bridge refused", refused({"protocol": 1, "id": "x/y", "name": "Y", "version": "1", "parent": "nobody", "device": "y", "key": KEY}))

# ---- connect
fb = FakeBridge(EP_PORT, outputs=OUTS, inputs=INS, key=KEY)
check("welcomed", fb.connected.wait(5))
b = wait(lambda: (lambda b: b if b and b["online"] and len(b["outputs"]) == 2 else None)(bridge()))
check("listed in /api/bridges, online, with its devices", b and b["name"] == "Kitchen" and b["version"] == "test-bridge" and [i["dev"] for i in b["inputs"]] == ["system", "line-in"], b)
check("this server listed too", any(x["id"] == "server" and x["this_server"] for x in api("/api/bridges")))
check("config sent: cards on, system sound on, audio input off", wait(lambda: fb.configs and fb.configs[-1] == {"outputs": {"virtual-1": {"enabled": True}, "virtual-2": {"enabled": True}}, "inputs": {"system": {"enabled": True}, "line-in": {"enabled": False}}}), fb.configs[-1:])
o1 = wait(lambda: output(C1))
check("card 1 is an output named after bridge and card", o1 and o1["name"] == "Kitchen · USB DAC" and o1["kind"] == "endpoint" and o1["bridge"] == "kitchen", o1)
check("card 2 too, each with a zone", wait(lambda: output(C2)) and wait(lambda: zone_of(C2)))
live = {i["id"]: i for i in api("/api/inputs")}
check("system sound is a live input", live.get("bi:kitchen:system", {}).get("name") == "Kitchen system audio" and live["bi:kitchen:system"]["kind"] == "system", list(live))
check("audio input not offered while off", "bi:kitchen:line-in" not in live)
check("system sound blocked in the bridge's own zones", zone_of(C1) in live["bi:kitchen:system"]["blocked_zones"] and zone_of(C2) in live["bi:kitchen:system"]["blocked_zones"])
check("…playing it there refused", status("POST", f"/api/zones/{zone_of(C1)}/input", {"id": "bi:kitchen:system"}) == 409)

# ---- the server's settings
r = call("PUT", "/api/bridges/kitchen/devices/virtual-2", {"enabled": False})
check("card switched off", next(o for o in r["outputs"] if o["dev"] == "virtual-2")["enabled"] is False)
check("…its output goes away", wait(lambda: not output(C2)))
check("…and the bridge doesn't reopen it", wait(lambda: "virtual-2" not in fb.cards) and (time.sleep(1) or not output(C2)))
check("a card that's off is refused", refused({"protocol": 1, "id": "kitchen/virtual-2", "name": "X", "version": "1", "parent": "kitchen", "device": "virtual-2", "key": KEY}))
call("PUT", "/api/bridges/kitchen/devices/virtual-1", {"name": "Desk"})
check("card renamed: output follows", wait(lambda: (output(C1) or {}).get("name") == "Kitchen · Desk"), output(C1))
call("PUT", "/api/bridges/kitchen", {"name": "Studio"})
check("bridge renamed: card and system sound follow", wait(lambda: (output(C1) or {}).get("name") == "Studio · Desk") and wait(lambda: any(i["name"] == "Studio system audio" for i in api("/api/inputs"))), output(C1))
check("bad format refused", status("PUT", "/api/bridges/kitchen/devices/virtual-1", {"format": "mp3"}) == 400)
check("unknown device → 404", status("PUT", "/api/bridges/kitchen/devices/nope", {"enabled": True}) == 404)

# ---- audio input: switched on, played on the bridge's own card (s24), bit-exact
call("PUT", "/api/bridges/kitchen/devices/virtual-1", {"format": "s24"})
check("format s24: the card reconnects with it", wait(lambda: fb.cards.get("virtual-1") and fb.cards["virtual-1"].fmt == "s24" and output(C1)))
call("PUT", "/api/bridges/kitchen/devices/line-in", {"enabled": True})
li = wait(lambda: next((i for i in api("/api/inputs") if i["id"] == "bi:kitchen:line-in"), None))
check("audio input switched on: live input with its format", li and (li["kind"], li["rate"], li["bits"], li["device"]) == ("input", 96000, 24, "Studio"), li)
check("…and not blocked on its own bridge (no feedback rule)", li and li["blocked_zones"] == [])
card = fb.cards["virtual-1"]
api(f"/api/zones/{zone_of(C1)}/input", {"id": "bi:kitchen:line-in"})
st = wait(lambda: next((e[1] for e in fb.log if e[0] == "input_start" and e[1]["dev"] == "line-in"), None))
check("server asks the bridge for the input (lossless)", st and (st["rate"], st["channels"], st["format"]) == (96000, 2, "flac"), st)
check("card configured 96 kHz stereo", wait(lambda: (96000, 2) in card.configs), card.configs)
time.sleep(1.5)
card.samples.clear()
time.sleep(2.5)
got = list(card.samples)
breaks = sum(1 for a, c in zip(got, got[1:]) if (c + 125) % 251 != (a + 125 + 1) % 251)
check("input arrives on the card bit-exact and contiguous", len(got) > 96000 * 2 and all(-125 <= v <= 125 for v in got) and breaks <= 2, f"{len(got)} samples, {breaks} breaks")
check("signal path: audio input, lossless", (lambda p: p and p["source"][0]["label"] == "Audio input" and p["source"][0]["quality"] == "lossless")(api(f"/api/zones/{zone_of(C1)}").get("signal_path")))
check("recording shown", next(i for i in api("/api/inputs") if i["id"] == "bi:kitchen:line-in")["active"])
fb.raw(20, struct.pack("<HBq", 99, 2, 0) + b"\0\0\0")
check("input data for an unknown index is ignored", bridge()["online"])
api(f"/api/zones/{zone_of(C1)}/control", {"action": "stop"})
check("stop: server tells the bridge", wait(lambda: ("input_stop", "line-in") in fb.log, 5))

# ---- a bridge's devices change (card unplugged)
fb.set_devices(outputs=[OUTS[0]])
check("card removed from the list: gone from the bridge's devices", wait(lambda: [o["dev"] for o in bridge()["outputs"]] == ["virtual-1"]))

# ---- a card and an input with the same id (ALSA's duplex devices, e.g. alsa:default)
fb.set_devices(inputs=INS + [{"dev": "virtual-1", "name": "Same-id input", "kind": "input", "rate": 48000, "channels": 2, "bits": 16}])
wait(lambda: any(i["dev"] == "virtual-1" for i in bridge()["inputs"]))
r = call("PUT", "/api/bridges/kitchen/devices/virtual-1", {"enabled": True, "kind": "input"})
check("same id: kind input switches the input", next(i for i in r["inputs"] if i["dev"] == "virtual-1")["enabled"] is True, r["inputs"])
check("…and leaves the card alone", next(o for o in r["outputs"] if o["dev"] == "virtual-1")["enabled"] is True and wait(lambda: output(C1)))
r = call("PUT", "/api/bridges/kitchen/devices/virtual-1", {"name": "Card name", "kind": "output"})
check("…kind output renames the card only", next(o for o in r["outputs"] if o["dev"] == "virtual-1")["name"] == "Card name" and next(i for i in r["inputs"] if i["dev"] == "virtual-1")["name"] == "Same-id input", r)
call("PUT", "/api/bridges/kitchen/devices/virtual-1", {"name": "Desk", "kind": "output"})
check("bad kind refused", status("PUT", "/api/bridges/kitchen/devices/virtual-1", {"enabled": True, "kind": "both"}) == 400)
fb.set_devices(inputs=INS)

# ---- reconnect keeps the settings
fb.close()
check("bridge gone: offline", wait(lambda: not bridge()["online"]))
check("…its outputs and inputs gone", wait(lambda: not output(C1) and not any(i["id"].startswith("bi:kitchen:") for i in api("/api/inputs"))))
fb = FakeBridge(EP_PORT, outputs=OUTS, inputs=INS, key=KEY)
check("reconnected", wait(lambda: bridge()["online"]))
check("settings kept: card 2 off, names, format, input on", wait(lambda: fb.configs and fb.configs[-1]["outputs"] == {"virtual-1": {"enabled": True, "format": "s24"}, "virtual-2": {"enabled": False}} and fb.configs[-1]["inputs"]["line-in"]["enabled"]), fb.configs[-1:])
check("…output name kept", wait(lambda: (output(C1) or {}).get("name") == "Studio · Desk"))
check("forgetting a connected bridge refused", status("DELETE", "/api/bridges/kitchen") == 400)
fb.close()
wait(lambda: not bridge()["online"])
check("forget an offline bridge", status("DELETE", "/api/bridges/kitchen") == 200 and not bridge())

print(json.dumps({"ok": ok, "fail": fail}))
