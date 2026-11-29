"""Built-in plugins (plugins plan, phase 7): Hearth's own optional features listed in
Settings → Plugins and switchable. Switched off, their routes answer 409 and the web app is told
(builtins_off); switched on again, everything is back. Defaults: everything on."""
import json, os, sys, urllib.error, urllib.request

B = os.environ.get("HEARTH_URL", "http://127.0.0.1:9350")
ok = fail = 0


def check(name, cond, info=""):
    global ok, fail
    ok, fail = (ok + 1, fail) if cond else (ok, fail + 1)
    print("PASS" if cond else "FAIL", name, "" if cond else info, flush=True)


def call(path, method="GET", body=None):
    r = urllib.request.Request(B + path, method=method, data=json.dumps(body).encode() if body is not None else None, headers={"content-type": "application/json"})
    try:
        with urllib.request.urlopen(r, timeout=10) as res:
            t = res.read()
            return res.status, (json.loads(t) if t else None)
    except urllib.error.HTTPError as e:
        t = e.read()
        try:
            return e.code, json.loads(t)
        except Exception:
            return e.code, None


def switch(bid, on):
    return call(f"/api/plugins/{bid}", "PUT", {"enabled": on})


st, r = call("/api/plugins")
ids = [b["id"] for b in (r or {}).get("builtins", [])]
check("Settings → Plugins lists the built-in plugins", st == 200 and {"core.party", "core.alarms", "core.reports", "core.radio", "core.recording", "core.vu"} <= set(ids), r)
check("…all on by default", st == 200 and all(b["enabled"] for b in r["builtins"]), r and r.get("builtins"))
check("…apart from the installed plugins", st == 200 and all(not p["id"].startswith("core.") for p in r["plugins"]))
check("…with which need a restart", any(b["id"] == "core.upnp" and b["restart"] for b in r["builtins"]) and any(b["id"] == "core.alarms" and not b["restart"] for b in r["builtins"]))
check("nothing is off for the web app", call("/api/plugins/active")[1].get("builtins_off") == [])

zone = call("/api/zones")[1][0]["id"]
# each built-in: a route of it works, off → 409 naming it, on → works again
cases = [
    ("core.alarms", "/api/alarms"),
    ("core.reports", "/api/reports/top"),
    ("core.radio", "/api/radio/stations"),
    ("core.recording", "/api/drafts"),
    ("core.recording", "/api/rips"),
    ("core.foryou", "/api/foryou"),
    ("core.recognition", "/api/recognition"),
]
for bid, path in cases:
    before = call(path)[0]
    st, off = switch(bid, False)
    after, body = call(path)
    check(f"{bid} off: {path} answers 409, naming it", st == 200 and off["enabled"] is False and after == 409 and body and body.get("builtin") == bid and "switched off" in body.get("error", ""), (st, off, after, body))
    check(f"…the web app is told", bid in call("/api/plugins/active")[1]["builtins_off"])
    switch(bid, True)
    check(f"{bid} on again: {path} works as before ({before})", call(path)[0] == before and bid not in call("/api/plugins/active")[1]["builtins_off"])

# party mode: off, it can't be started and the zone shows none
switch("core.party", False)
st, _ = call(f"/api/zones/{zone}/party", "PUT", {"on": True})
check("party mode off: it can't be switched on in a zone", st == 409, st)
check("…and the zone shows no party", call(f"/api/zones/{zone}")[1].get("party") is None)
switch("core.party", True)
st, _ = call(f"/api/zones/{zone}/party", "PUT", {"on": True})
check("party mode on again: a zone can have a party", st in (200, 204) and call(f"/api/zones/{zone}")[1].get("party") is not None, st)
call(f"/api/zones/{zone}/party", "PUT", {"on": False})

# streaming: TIDAL off leaves it out of the services
switch("core.tidal", False)
names = [x["service"] for x in call("/api/services")[1]]
check("TIDAL off: not among the streaming services", "tidal" not in names, names)
check("…its routes answer 409", call("/api/services/tidal/search?q=x")[0] == 409)
switch("core.tidal", True)
check("TIDAL on again: listed", "tidal" in [x["service"] for x in call("/api/services")[1]])

# only on/off for a built-in; unknown ones stay unknown
check("a built-in only takes on or off", call("/api/plugins/core.alarms", "PUT", {"approve": []})[0] == 400)
check("a built-in can't be removed", call("/api/plugins/core.alarms", "DELETE")[0] in (404, 409))
check("everything is on again at the end", all(b["enabled"] for b in call("/api/plugins")[1]["builtins"]))
print(json.dumps({"ok": ok, "fail": fail}))
