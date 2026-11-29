"""Plugins plan, phase 4: plugin backends (WASM). argv: the fake web server's state file.

The plugins folder holds tests/plugins/wasmtest (a backend that counts what it gets and
misbehaves when told to) and examples/plugins/listenbrainz (its hosts extended by run.sh with
127.0.0.1, where tests/fakes/fake_http.py plays ListenBrainz). Silent virtual output only; the
Last.fm rule shortened by 10 (a play counts after 3 s and half its length).

1. Switched on: init runs, a schedule ticks every second, events arrive (zone changes, plays
   started and ended with what was heard and whether it counts), Settings → Plugins shows it
   running with its log.
2. HTTP: a listed host answers; a host not listed is refused before any request is made.
3. Notifications go out; changing settings restarts the backend.
4. Failures: a trap, a call that runs out of time, too much memory: each recorded with its
   error; three traps in a row switch the plugin off; switching it on again starts afresh.
5. ListenBrainz: counted plays are submitted with the token, "playing now" too; a failed
   submission is kept to send again.
"""
import json, os, sys, time, urllib.error, urllib.request

B = os.environ.get("HEARTH_URL", "http://127.0.0.1:9350")
FAKE = sys.argv[1]
HTTP = "http://127.0.0.1:18700"
ok = fail = 0


def check(name, cond, info=""):
    global ok, fail
    ok, fail = (ok + 1, fail) if cond else (ok, fail + 1)
    print("PASS" if cond else "FAIL", name, "" if cond else info, flush=True)


def call(method, path, body=None):
    r = urllib.request.Request(B + path, method=method, data=json.dumps(body).encode() if body is not None else None, headers={"content-type": "application/json"})
    try:
        with urllib.request.urlopen(r, timeout=20) as res:
            t = res.read()
            return res.status, json.loads(t) if t else None
    except urllib.error.HTTPError as e:
        return e.code, None


def get(path):
    return call("GET", path)[1]


def wait(cond, timeout=15):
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


def plugin(pid):
    return next((p for p in get("/api/plugins")["plugins"] if p["id"] == pid), None)


def kv(pid, key):
    code, r = call("GET", f"/api/plugins/{pid}/storage/shared/{key}")
    return r.get("value") if code == 200 and r else None


def fake():
    return json.load(open(FAKE))


zone = get("/api/zones")[0]
Z = zone["id"]
album = next(a for a in get("/api/albums") if a["title"] == "First Light")  # three 4 s tones


def ctl(action, **kw):
    call("POST", f"/api/zones/{Z}/control", {"action": action, **kw})


def zone_change():
    """Something that makes the zone change (and so a zone_changed event)."""
    st = get(f"/api/zones/{Z}")["state"]
    ctl("pause" if st == "playing" else "play")


# ---- 1. switched on
p = plugin("wasmtest")
check("listed with its backend, off", p and p["backend"] is True and p["enabled"] is False and not p.get("backend_status"), p)
perms = [x["id"] for x in p["permissions"]]
code, _ = call("PUT", "/api/plugins/wasmtest", {"approve": perms, "enabled": True, "settings": {"url_ok": f"{HTTP}/hello", "url_bad": "http://localhost:18700/hello"}})
check("approved and switched on", code == 200)
check("init ran once", wait(lambda: kv("wasmtest", "inits") == 1), kv("wasmtest", "inits"))
check("a schedule ticks every second", wait(lambda: (kv("wasmtest", "ticks") or 0) >= 3, 10), kv("wasmtest", "ticks"))
p = plugin("wasmtest")
check("Settings → Plugins: running, with its log", p["backend_status"].get("running") is True and any("wasmtest ready" in l for l in p["backend_log"]), (p["backend_status"], p["backend_log"]))

call("POST", f"/api/zones/{Z}/queue", {"album_id": album["id"], "mode": "replace"})
check("events arrive: zone changes, a play started", wait(lambda: {"zone_changed", "play_started"} <= set(kv("wasmtest", "types") or [])), kv("wasmtest", "types"))
last = wait(lambda: kv("wasmtest", "last_play"), 15)
check("…a play ended, with what was heard and whether it counts", last and last["title"] == "Tone 1" and last["counted"] is True and 3000 <= last["heard_ms"] <= 5500, last)
ctl("stop")
time.sleep(1)

# ---- 2. HTTP
inits = kv("wasmtest", "inits")
call("PUT", "/api/plugins/wasmtest", {"settings": {"mode": "http"}})
check("changing a setting restarts the backend", wait(lambda: kv("wasmtest", "inits") == inits + 1), (inits, kv("wasmtest", "inits")))
hello_before = sum(1 for r in fake()["requests"] if r["path"] == "/hello")
zone_change()
okr = wait(lambda: kv("wasmtest", "http_ok"))
check("HTTP to a listed host works", okr and okr.get("status") == 200 and okr.get("body") == "hi", okr)
bad = wait(lambda: kv("wasmtest", "http_bad"))
check("…a host not listed is refused", bad and "error" in bad and "status" not in bad, bad)
time.sleep(1.5)
rounds = kv("wasmtest", "http_rounds") or 0
hellos = sum(1 for r in fake()["requests"] if r["path"] == "/hello") - hello_before
check("…and never reached (one request per round, from the listed host only)", rounds >= 1 and hellos == rounds, (rounds, hellos))

# ---- 3. notifications
call("PUT", "/api/plugins/wasmtest", {"settings": {"mode": "notify"}})
wait(lambda: plugin("wasmtest")["backend_status"].get("running"))
time.sleep(1)
zone_change()
check("a notification goes out", wait(lambda: (kv("wasmtest", "notified") or 0) >= 1), kv("wasmtest", "notified"))

# ---- 3b. phase 5 host functions without their permissions: refused, not trapped
call("PUT", "/api/plugins/wasmtest", {"settings": {"mode": "denied"}})
wait(lambda: plugin("wasmtest")["backend_status"].get("running"))
time.sleep(1)
zone_change()
den = wait(lambda: kv("wasmtest", "denied"))
need = {"zones": "zones.read", "control": "zones.control", "library": "library.read", "levels": "audio.spectrum", "serial": "devices.serial", "write": "library.write"}
check("zone, library, library writes, levels and serial calls without their permissions are refused", den and all("error" in den[k] and p in den[k]["error"] for k, p in need.items()), den)
check("…and paths outside what plugins may read are refused too", den and "error" in den["outside"] and "can't read" in den["outside"]["error"], den and den.get("outside"))

# ---- 4. failures
check("a refused request didn't count as a failure", plugin("wasmtest")["backend_error"] == "" and plugin("wasmtest")["enabled"], plugin("wasmtest")["backend_error"])
call("PUT", "/api/plugins/wasmtest", {"settings": {"mode": "spin"}})
time.sleep(1.5)
t0 = time.time()
zone_change()
err = wait(lambda: (e := plugin("wasmtest")["backend_error"]) and e, 15)
check("a call that runs too long is stopped (after ~5 s)", err and ("timeout" in err.lower() or "timed out" in err.lower() or "interrupt" in err.lower()) and 3 < time.time() - t0 < 12, (err, round(time.time() - t0, 1)))
check("…the plugin stays on (one failure)", plugin("wasmtest")["enabled"] is True)

call("PUT", "/api/plugins/wasmtest", {"settings": {"mode": "memory"}})
time.sleep(1.5)
before = plugin("wasmtest")["backend_error"]
zone_change()
err = wait(lambda: (e := plugin("wasmtest")["backend_error"]) != before and e, 15)
check("too much memory is a failure too", bool(err), err)

# three traps switch it off (the failures above count as well: switched on afresh first)
call("PUT", "/api/plugins/wasmtest", {"enabled": False})
call("PUT", "/api/plugins/wasmtest", {"enabled": True, "settings": {"mode": "trap"}})
check("switched on again: its error is cleared", plugin("wasmtest")["backend_error"] == "")
time.sleep(1.5)
for _ in range(4):
    zone_change()
    time.sleep(0.8)
p = wait(lambda: (x := plugin("wasmtest")) and not x["enabled"] and x, 15)
check("three traps switch the plugin off", p is not None, plugin("wasmtest"))
check("…with the error shown", p and p["backend_error"].startswith("on_event") and "backtrace" not in p["backend_error"], p and p["backend_error"])
check("…the panic's message in its log", p and any("trapping on a zone change" in l for l in p["backend_log"]), p and p["backend_log"][-5:])
check("…and its log says so", p and any("switched off" in l for l in p["backend_log"]), p and p["backend_log"][-3:])
check("…the backend has stopped", wait(lambda: plugin("wasmtest")["backend_status"].get("running") is False), plugin("wasmtest")["backend_status"])
ticks = kv("wasmtest", "ticks")
time.sleep(2.5)
check("…and nothing runs any more", kv("wasmtest", "ticks") == ticks)

call("PUT", "/api/plugins/wasmtest", {"enabled": True, "settings": {"mode": "normal"}})
check("switched on again: it runs afresh", wait(lambda: plugin("wasmtest")["backend_status"].get("running") and plugin("wasmtest")["backend_error"] == ""), plugin("wasmtest"))

# init itself trapping counts too
call("PUT", "/api/plugins/wasmtest", {"settings": {"mode": "trap_init"}})
p = wait(lambda: (x := plugin("wasmtest")) and not x["enabled"] and x, 60)
check("a backend whose init keeps trapping is switched off too", p is not None and "init" in p["backend_error"], plugin("wasmtest")["backend_error"])
call("PUT", "/api/plugins/wasmtest", {"enabled": False, "settings": {"mode": "normal"}})

# ---- 5. ListenBrainz
lb = plugin("listenbrainz")
check("ListenBrainz: listed with frontend and backend", lb and lb["backend"] and lb["frontend"], lb)
code, _ = call("PUT", "/api/plugins/listenbrainz", {"approve": [x["id"] for x in lb["permissions"]], "enabled": True,
                                                   "settings": {"api_url": HTTP, "token": "test-token", "now_playing": True}})
check("…switched on", code == 200 and wait(lambda: plugin("listenbrainz")["backend_status"].get("running")), plugin("listenbrainz"))
call("POST", f"/api/zones/{Z}/queue", {"album_id": album["id"], "mode": "replace"})
listens = wait(lambda: (l := [x for x in fake()["listens"] if x["type"] == "single"]) and len(l) >= 2 and l, 25)
check("counted plays are submitted, with the token", listens and all(x["token"] == "test-token" for x in listens) and [x["track_metadata"]["track_name"] for x in listens[:2]] == ["Tone 1", "Tone 2"], listens)
check("…with artist, album and when they were heard", listens and listens[0]["track_metadata"].get("artist_name") == "Test Band" and listens[0]["track_metadata"].get("release_name") == "First Light" and isinstance(listens[0].get("listened_at"), int), listens and listens[0])
check("…and what is playing now", any(x["type"] == "playing_now" and x["track_metadata"]["track_name"] == "Tone 1" and "listened_at" not in x for x in fake()["listens"]), [x["type"] for x in fake()["listens"]])
check("…the plugin counts them", wait(lambda: (kv("listenbrainz", "sent") or 0) >= 2), kv("listenbrainz", "sent"))
ctl("stop")
time.sleep(1)
# a failed submission is kept for later
urllib.request.urlopen(f"{HTTP}/fail?n=50").read()
call("POST", f"/api/zones/{Z}/queue", {"album_id": album["id"], "mode": "replace"})
q = wait(lambda: kv("listenbrainz", "queue"), 20)
check("a failed submission is kept to send again", q and q[0]["track_metadata"]["track_name"] == "Tone 1", q)
ctl("stop")

print(json.dumps({"ok": ok, "fail": fail}))
