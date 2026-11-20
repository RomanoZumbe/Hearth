"""Zones survive restarts. Phase "setup" builds a layout; phase "check" verifies it after restart."""
import json, os, sys, time, urllib.request

B = os.environ.get("HEARTH_URL", "http://127.0.0.1:9350")
phase = sys.argv[1]
ok = fail = 0


def check(name, cond, info=""):
    global ok, fail
    if cond:
        ok += 1
        print("PASS", name)
    else:
        fail += 1
        print("FAIL", name, info)


def api(path, body=None):
    req = urllib.request.Request(B + path, data=json.dumps(body).encode() if body is not None else None,
                                 method="POST" if body is not None else "GET", headers={"content-type": "application/json"})
    t = urllib.request.urlopen(req, timeout=10).read()
    return json.loads(t) if t else None


def zone_named(name):
    return next((z for z in api("/api/zones") if z["name"] == name), None)


if phase == "setup":
    # start from three separate, idle zones (a previous phase may have left a group)
    for z in api("/api/zones"):
        if len(z["outputs"]) > 1:
            api(f"/api/zones/{z['id']}/ungroup", {})
    time.sleep(0.5)
    v1, v2, v3 = (zone_named(f"Virtual Output {i}") for i in (1, 2, 3))
    api(f"/api/zones/{v1['id']}/group", {"zones": [v2["id"]]})
    alb = api("/api/albums")[0]
    api(f"/api/zones/{v1['id']}/queue", {"album_id": alb["id"], "mode": "replace", "start": 1})
    time.sleep(1)
    api(f"/api/zones/{v1['id']}/control", {"action": "seek", "position_ms": 30000})
    api(f"/api/zones/{v1['id']}/control", {"action": "repeat", "mode": "all"})
    api(f"/api/zones/{v3['id']}/queue", {"album_id": alb["id"], "mode": "replace", "start": 2})
    time.sleep(1.5)
    g = next(z for z in api("/api/zones") if len(z["outputs"]) == 2)
    check("setup: group playing track 2 near 30 s", g["state"] == "playing" and g["index"] == 1 and 29000 < g["position_ms"] < 40000, (g["state"], g["index"], g["position_ms"]))
else:
    expect_pos = phase == "check"  # after a crash the position is from the last periodic save
    deadline = time.time() + 10
    g = None
    while time.time() < deadline:
        g = next((z for z in api("/api/zones") if len(z["outputs"]) == 2), None)
        if g and g["queue"]:
            break
        time.sleep(0.3)
    check("group restored", g is not None and sorted(o["name"] for o in g["outputs"]) == ["Virtual Output 1", "Virtual Output 2"], g and [o["name"] for o in g["outputs"]])
    if g:
        check("queue restored", len(g["queue"]) == 3 and g["index"] == 1, (len(g["queue"]), g["index"]))
        check("paused, not playing", g["state"] in ("paused", "stopped"), g["state"])
        check("position kept", 25000 < g["position_ms"] < 60000, g["position_ms"])
        check("repeat kept", g["repeat"] == "all", g["repeat"])
    v3 = zone_named("Virtual Output 3")
    check("single zone queue restored", v3 is not None and len(v3["queue"]) == 3 and v3["index"] == 2, v3 and (len(v3["queue"]), v3["index"]))
    check("three outputs, two zones", len(api("/api/zones")) == 2)
    # resume works from the restored position
    if g:
        api(f"/api/zones/{g['id']}/control", {"action": "play"})
        time.sleep(1.5)
        g2 = next(z for z in api("/api/zones") if z["id"] == g["id"])
        check("resumes from saved position", g2["state"] == "playing" and g2["position_ms"] >= g["position_ms"], (g2["state"], g2["position_ms"]))
        api(f"/api/zones/{g['id']}/control", {"action": "stop"})
print(json.dumps({"ok": ok, "fail": fail}))
