import json, sys, time, urllib.request, urllib.error
B = __import__("os").environ.get("HEARTH_URL", "http://127.0.0.1:9350"); LOG = sys.argv[1]; phase = sys.argv[2]
ok = fail = 0
def check(n, c, i=""):
    global ok, fail
    if c: ok += 1; print("PASS", n)
    else: fail += 1; print("FAIL", n, i)
def api(p, b=None):
    r = urllib.request.urlopen(urllib.request.Request(B + p, data=json.dumps(b).encode() if b is not None else None, method="POST" if b is not None else "GET", headers={"content-type": "application/json"}), timeout=10)
    t = r.read(); return json.loads(t) if t else None
def wait(c, t=8):
    end = time.time() + t
    while time.time() < end:
        try:
            v = c()
            if v: return v
        except Exception: pass
        time.sleep(0.2)
def fakevol(): return json.load(open(LOG))["volume"]
def out(): return next(o for o in api("/api/outputs") if o["kind"] == "mpd")
OID = "mpd:127.0.0.1-16600"
wait(lambda: out(), 15)
if phase == "1":
    check("initial: fake 40 -> slider 40", out()["volume"] == 40 and out()["volume_min"] == 0)
    e = api(f"/api/outputs/{OID}/range", {"min": 20, "max": 60})
    check("range saved", (e["volume_min"], e["volume_max"]) == (20, 60))
    check("device level kept, slider moves to 50", e["volume"] == 50 and fakevol() == 40, (e["volume"], fakevol()))
    for ui, dev in [(100, 60), (1, 20), (50, 40), (0, 0), (75, 50)]:
        api(f"/api/outputs/{OID}/volume", {"volume": ui})
        check(f"slider {ui} -> device {dev}", wait(lambda: fakevol() == dev), fakevol())
    z = next(z for z in api("/api/zones") if any(o["id"] == OID for o in z["outputs"]))
    api(f"/api/zones/{z['id']}/control", {"action": "volume", "volume": 100})
    check("zone volume uses range (100 -> 60)", wait(lambda: fakevol() == 60), fakevol())
    check("zone snapshot shows slider value", wait(lambda: next(o for o in api(f"/api/zones/{z['id']}")["outputs"])["volume"] == 100))
    e = api(f"/api/outputs/{OID}/range", {"min": 0, "max": 30})
    check("narrower max pulls device down", wait(lambda: fakevol() == 30) and e["volume"] == 100, (fakevol(), e["volume"]))
    try:
        api(f"/api/outputs/{OID}/range", {"min": 50, "max": 50}); check("invalid range rejected", False)
    except urllib.error.HTTPError as er: check("invalid range rejected", er.code == 400)
    e = api(f"/api/outputs/{OID}/range", {"min": None, "max": None})
    check("reset keeps level", (e["volume_min"], e["volume_max"], e["volume"]) == (0, 100, 30) and fakevol() == 30, e)
    api(f"/api/outputs/{OID}/range", {"min": 20, "max": 60})
    check("set 20-60 for restart test", out()["volume"] == 25)
    n = api("/api/outputs"); nul = next(o for o in n if o["kind"] == "null")
    api(f"/api/outputs/{nul['id']}/range", {"min": 0, "max": 50})
    check("software output range stored", next(o for o in api("/api/outputs") if o["kind"] == "null")["volume_max"] == 50)
else:
    o = out()
    check("range persisted across restart", (o["volume_min"], o["volume_max"]) == (20, 60), o)
    check("device 30 read back as slider 25", o["volume"] == 25 and fakevol() == 30, (o["volume"], fakevol()))
print(json.dumps({"ok": ok, "fail": fail}))
