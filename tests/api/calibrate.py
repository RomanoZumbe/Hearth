"""Speaker calibration: signal timing, latency from (simulated) heard times, compensation status."""
import json, os, sys, time, urllib.error, urllib.request

B = os.environ.get("HEARTH_URL", "http://127.0.0.1:9350")
ok = fail = 0


def check(name, cond, info=""):
    global ok, fail
    if cond:
        ok += 1
        print("PASS", name)
    else:
        fail += 1
        print("FAIL", name, info)


def api(path, body=None, method=None):
    r = urllib.request.Request(B + path, data=json.dumps(body).encode() if body is not None else None,
                               method=method or ("POST" if body is not None else "GET"), headers={"content-type": "application/json"})
    try:
        res = urllib.request.urlopen(r, timeout=15)
        t = res.read()
        return res.status, (json.loads(t) if t else None)
    except urllib.error.HTTPError as e:
        return e.code, json.loads(e.read() or b"null")


outs = api("/api/outputs")[1]
mpd = next(o for o in outs if o["kind"] == "mpd")["id"]
nul = next(o for o in outs if o["kind"] == "null")["id"]
out = lambda oid: next(o for o in api("/api/outputs")[1] if o["id"] == oid)
zone_of = lambda oid: next(z for z in api("/api/zones")[1] if any(o["id"] == oid for o in z["outputs"]))


def heard(sig, latency_ms, jitter=(0, 1, -1, 2, 0)):
    return [sig["starts_at"] + (off + latency_ms + j) * 1_000_000 for off, j in zip(sig["offsets_ms"], jitter)]


# a self-buffering device (like Sonos): 1.6 s
code, sig = api(f"/api/outputs/{mpd}/calibration", {})
check("signal starts with known timing", code == 200 and sig["offsets_ms"] == [1000, 2000, 3000, 4000, 5000] and sig["starts_at"] > 0, (code, sig))
check("signal plays in the zone", zone_of(mpd)["now_playing"]["title"] == "Calibration")
code, res = api(f"/api/outputs/{mpd}/calibration/result", {"starts_at": sig["starts_at"], "onsets": heard(sig, 1600)})
check("latency measured", code == 200 and res["latency_ms"] == 1600 and res["matched"] == 5, (code, res))
check("stored on the output", out(mpd)["latency_ms"] == 1600)
check("zone cleared afterwards", time.sleep(0.5) or not zone_of(mpd)["queue"])

# a Hearth output with Bluetooth-like delay: 200 ms; re-measuring while compensated gives the same
code, sig = api(f"/api/outputs/{nul}/calibration", {})
code, res = api(f"/api/outputs/{nul}/calibration/result", {"starts_at": sig["starts_at"], "onsets": heard(sig, 200)})
check("synced output: 200 ms", res.get("latency_ms") == 200, res)
code, sig = api(f"/api/outputs/{nul}/calibration", {})
code, res = api(f"/api/outputs/{nul}/calibration/result", {"starts_at": sig["starts_at"], "onsets": heard(sig, 0)})
check("re-measure while compensated: still 200 ms raw", res.get("latency_ms") == 200, res)

# errors
code, sig = api(f"/api/outputs/{nul}/calibration", {})
code, res = api(f"/api/outputs/{nul}/calibration/result", {"starts_at": sig["starts_at"], "onsets": heard(sig, 300)[:2]})
check("too few chirps rejected", code == 422 and "only 2" in res["error"], (code, res))
code, sig = api(f"/api/outputs/{nul}/calibration", {})
code, res = api(f"/api/outputs/{nul}/calibration/result", {"starts_at": sig["starts_at"], "onsets": heard(sig, 300, (0, 80, -60, 0, 0))})
# two echoes are set aside; 300 ms heard + 200 ms compensation already applied = 500 ms raw
check("outliers set aside", code == 200 and res["matched"] == 3 and res["latency_ms"] == 500, (code, res))
code, sig = api(f"/api/outputs/{nul}/calibration", {})
code, res = api(f"/api/outputs/{nul}/calibration/result", {"starts_at": sig["starts_at"], "onsets": heard(sig, 300, (0, 80, -60, 150, -120))})
check("measurements that don't agree are rejected", code == 422 and "of 5 chirps" in res["error"], (code, res))
api(f"/api/zones/{zone_of(nul)['id']}/control", {"action": "stop"})

# group the two: a calibrated mixed group counts as in sync
zm, zn = zone_of(mpd)["id"], zone_of(nul)["id"]
api(f"/api/zones/{zm}/group", {"zones": [zn]})
time.sleep(0.5)
g = zone_of(mpd)
check("calibrated mixed group is in sync", len(g["outputs"]) == 2 and g["in_sync"] is True, g.get("in_sync"))
code, res = api(f"/api/outputs/{nul}/calibration", {})
check("grouped speaker can't be calibrated", code == 409 and "ungroup" in res["error"], (code, res))
code, _ = api(f"/api/outputs/{mpd}/calibration", method="DELETE")
check("forget calibration", code == 204 and out(mpd)["latency_ms"] == 0)
check("uncalibrated mixed group not in sync", zone_of(mpd)["in_sync"] is False)

# manual sync fine-tuning on top of calibration
api(f"/api/zones/{zone_of(mpd)['id']}/ungroup", {})
time.sleep(0.5)
sig = api(f"/api/outputs/{mpd}/calibration", {})[1]
api(f"/api/outputs/{mpd}/calibration/result", {"starts_at": sig["starts_at"], "onsets": heard(sig, 1600)})
code, r = api(f"/api/outputs/{nul}/sync-offset", {"ms": 40})
check("set sync offset", code == 200 and r["sync_offset_ms"] == 40 and out(nul)["sync_offset_ms"] == 40, (code, r))
check("out of range refused", api(f"/api/outputs/{nul}/sync-offset", {"ms": 5000})[0] == 400)
zm, zn = zone_of(mpd)["id"], zone_of(nul)["id"]
if zm != zn:
    api(f"/api/zones/{zm}/group", {"zones": [zn]})
time.sleep(0.5)
api(f"/api/zones/{zm}/queue", {"album_id": api("/api/albums")[1][0]["id"], "mode": "replace"})
def delay_step():
    p = zone_of(nul).get("signal_path")
    o = next((x for x in (p or {}).get("outputs", []) if x["output_id"] == nul), None)
    return next((s for s in (o or {}).get("steps", []) if s["kind"] == "delay"), None)
st = None
for _ in range(30):
    st = delay_step()
    if st:
        break
    time.sleep(0.3)
want = 1600 - (out(nul)["latency_ms"] + 40)  # the virtual output was calibrated above
check(f"signal path: delayed {want} ms (1600 − calibrated − 40), fine-tuned +40", st and st["label"] == f"Delayed {want} ms" and "fine-tuned +40 ms" in st["detail"], st)
api(f"/api/zones/{zm}/control", {"action": "stop"})
code, _ = api(f"/api/outputs/{nul}/sync-offset", method="DELETE")
check("clear sync offset", code == 204 and out(nul)["sync_offset_ms"] == 0)
api(f"/api/outputs/{mpd}/calibration", method="DELETE")
code, _ = api(f"/api/outputs/{mpd}/sync-offset", {"ms": 1500})
check("a device tuned by ear counts as lined up", zone_of(mpd)["in_sync"] is True, zone_of(mpd).get("in_sync"))
api(f"/api/outputs/{mpd}/sync-offset", method="DELETE")
print(json.dumps({"ok": ok, "fail": fail}))
