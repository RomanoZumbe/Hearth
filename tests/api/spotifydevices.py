"""Spotify Connect plan, phase 3: Hearth's Spotify devices, with a fake browser instead of
Chromium and the SDK (tests/fakes/fake_browser.mjs), a fake pactl and a fake capture: the
sinks are files, nothing reaches the desktop's sound system, and zones play on virtual
outputs only. A device chosen for a speaker: its sink, its browser on the player page (secret
key; tokens over the socket), ready under Spotify's id; its protected live input, played in a
zone and never recorded; the socket refused without the key; a browser that stops started
again, with growing pauses while it keeps failing; renamed; stopped when the account logs out
and started when it logs in; removed.
argv: sinks folder, fake browser log, fake pactl log."""
import http.client, json, os, signal, sys, time, urllib.error, urllib.parse, urllib.request

B = os.environ.get("HEARTH_URL", "http://127.0.0.1:9350")
SINKS, BLOG, PLOG = sys.argv[1], sys.argv[2], sys.argv[3]
ok = fail = 0


def check(name, cond, info=""):
    global ok, fail
    ok, fail = (ok + 1, fail) if cond else (ok, fail + 1)
    print("PASS" if cond else "FAIL", name, "" if cond else info, flush=True)


def call(method, path, body=None):
    r = urllib.request.Request(B + path, method=method, data=json.dumps(body).encode() if body is not None else None, headers={"content-type": "application/json"})
    try:
        with urllib.request.urlopen(r, timeout=15) as res:
            t = res.read()
            return res.status, json.loads(t) if t else None
    except urllib.error.HTTPError as e:
        t = e.read()
        try:
            return e.code, json.loads(t) if t else None
        except ValueError:
            return e.code, None


def raw_get(url, headers=None):
    u = urllib.parse.urlsplit(url)
    c = http.client.HTTPConnection(u.hostname, u.port, timeout=15)
    c.request("GET", u.path + (f"?{u.query}" if u.query else ""), headers=headers or {})
    r = c.getresponse()
    return r.status, r.getheader("location"), r.read()


def login():
    s, loc, _ = raw_get(f"{B}/api/spotify/login?origin={urllib.parse.quote(B)}")
    s2, back, _ = raw_get(loc)
    raw_get(back)


def wait(cond, timeout=15):
    end = time.time() + timeout
    while time.time() < end:
        try:
            v = cond()
            if v:
                return v
        except Exception:
            pass
        time.sleep(0.1)
    return None


def devices():
    return call("GET", "/api/spotify")[1]["devices"]


def dev():
    d = devices()
    return d[0] if d else None


def blog():
    try:
        return [json.loads(l) for l in open(BLOG)]
    except FileNotFoundError:
        return []


def plog():
    try:
        return [json.loads(l) for l in open(PLOG)]
    except FileNotFoundError:
        return []


def alive(pid):
    try:
        os.kill(pid, 0)
        return True
    except OSError:
        return False


def inputs():
    return {i["id"]: i for i in call("GET", "/api/inputs")[1]}


def socket_status(path):
    u = urllib.parse.urlsplit(B)
    c = http.client.HTTPConnection(u.hostname, u.port, timeout=10)
    c.request("GET", path, headers={"Connection": "Upgrade", "Upgrade": "websocket", "Sec-WebSocket-Version": "13", "Sec-WebSocket-Key": "dGhlIHNhbXBsZSBub25jZQ=="})
    return c.getresponse().status


call("PUT", "/api/spotify", {"client_id": "testclient"})
login()
check("logged in to the fake Spotify", call("GET", "/api/spotify")[1]["account"]["connected"])
check("no devices yet, no browser started", devices() == [] and blog() == [], (devices(), blog()))

# ---- choosing
c, r = call("PUT", "/api/spotify/devices", [{"output": "null-1", "name": ""}])
check("a device needs a name", c == 400, (c, r))
c, r = call("PUT", "/api/spotify/devices", [{"output": "null-1", "name": "A"}, {"output": "null-1", "name": "B"}])
check("one device per speaker", c == 400, (c, r))
c, r = call("PUT", "/api/spotify/devices", [{"output": f"null-{i}", "name": f"D{i}"} for i in range(9)])
check("at most eight devices", c == 400 and "8" in (r or {}).get("error", ""), (c, r))
c, r = call("PUT", "/api/spotify/devices", [{"output": "null-1", "name": "Hearth – Kitchen"}])
check("a device for the first speaker is saved", c == 200 and r["devices"][0]["name"] == "Hearth – Kitchen", (c, r))
d = wait(lambda: dev() if dev()["state"] == "ready" else None)
check("…its browser starts and the SDK device is ready, under Spotify's id", d and d["spotify_id"] == f"fake-{d['id']}" and d["restarts"] == 0 and d["error"] is None, dev())
DID = dev()["id"]
SINK = f"hearth_spotify_{DID}"
INPUT = f"spotify:{DID}"
starts = [e for e in blog() if e["event"] == "start"]
u = urllib.parse.urlsplit(starts[0]["url"]) if starts else None
qs = urllib.parse.parse_qs(u.query) if u else {}
check("the browser opens the player page on the loopback address, with the device and a secret key",
      u and u.netloc == urllib.parse.urlsplit(B).netloc and u.path == "/spotify/player.html" and qs.get("device") == [DID] and len(qs.get("key", [""])[0]) == 48, starts)
check("…and plays into its own sink (PULSE_SINK)", starts and starts[0]["sink"] == SINK, starts)
init = [e for e in blog() if e["event"] == "init"]
tok = [e for e in blog() if e["event"] == "token"]
check("the page gets its name, the SDK's address and the account's token over the socket",
      init and init[0]["name"] == "Hearth – Kitchen" and init[0]["sdk"] == "https://sdk.scdn.co/spotify-player.js" and init[0]["token"].startswith("UTOKEN-"), init)
check("…and a token whenever it asks", tok and tok[0]["token"].startswith("UTOKEN-"), tok)
pl = plog()
check("the sink: stale ones looked for, then a null sink made for the device",
      pl[:1] == [["list", "short", "modules"]] and any(a[:2] == ["load-module", "module-null-sink"] and f"sink_name={SINK}" in a for a in pl), pl)
log_text = open(os.path.join(os.path.dirname(BLOG), "logs", "spotifydevices-server.log")).read() if os.path.exists(os.path.join(os.path.dirname(BLOG), "logs", "spotifydevices-server.log")) else ""
check("the device's key and the tokens never appear in the server's log", qs and qs["key"][0] not in log_text and "UTOKEN" not in log_text and "REFRESH" not in log_text)

# ---- the socket is only for the page
check("the socket without the key: refused", socket_status(f"/api/spotify/devices/{DID}/socket?key=wrong") == 403)
check("…for a device that doesn't exist: refused", socket_status(f"/api/spotify/devices/nope/socket?key={qs['key'][0]}") == 403)

# ---- the input
inp = inputs().get(INPUT)
check("a live input for the device: named after it, protected", inp and inp["name"] == "Spotify (Hearth – Kitchen)" and inp["protected"] and inp["device"] == "Spotify", inp)
zone = next(z for z in call("GET", "/api/zones")[1] if [o["id"] for o in z["outputs"]] == ["null-1"])
c, _ = call("POST", f"/api/zones/{zone['id']}/input", {"id": INPUT})
z = wait(lambda: (lambda z: z if z["state"] == "playing" and z.get("input") == INPUT else None)(call("GET", f"/api/zones/{zone['id']}")[1]))
check("the zone of that speaker plays the device's input (virtual output)", c == 202 and z, call("GET", f"/api/zones/{zone['id']}")[1].get("state"))
time.sleep(2)
inp = inputs()[INPUT]
check("…the capture runs and keeps running (the sink's sound arrives)", inp["active"] and inp["listeners"] >= 1 and call("GET", f"/api/zones/{zone['id']}")[1]["state"] == "playing", inp)
c, r = call("POST", f"/api/inputs/{urllib.parse.quote(INPUT, safe='')}/record")
check("recording it is refused: Spotify only allows listening", c == 400 and "can't be recorded" in (r or {}).get("error", ""), (c, r))
# the owner may allow it (Settings → Spotify); a partial update keeps the other options
c, r = call("PUT", "/api/spotify/options", {"allow_recording": True})
check("allowing recording: saved, the volume option kept", c == 200 and r["options"] == {"volume_follows": True, "allow_recording": True, "listener": None}, (c, r))
c, r = call("PUT", "/api/spotify/options", {"listener": 999999})
check("whose listening Spotify is: an unknown person is refused", c == 400 and "no user" in (r or {}).get("error", ""), (c, r))
check("…and nothing changed", call("GET", "/api/spotify")[1]["options"]["listener"] is None)
check("…the input is no longer protected", not inputs()[INPUT]["protected"], inputs()[INPUT])
c, r = call("POST", f"/api/inputs/{urllib.parse.quote(INPUT, safe='')}/record")
check("…and recording it starts a draft", c in (200, 202) and (r or {}).get("draft_id"), (c, r))
call("DELETE", f"/api/inputs/{urllib.parse.quote(INPUT, safe='')}/record")
time.sleep(1)
c, r = call("PUT", "/api/spotify/options", {"allow_recording": False})
check("switched off again: protected, recording refused", c == 200 and inputs()[INPUT]["protected"] and call("POST", f"/api/inputs/{urllib.parse.quote(INPUT, safe='')}/record")[0] == 400, (c, r))
call("POST", f"/api/zones/{zone['id']}/control", {"action": "stop"})

# ---- a browser that stops
pid = starts[-1]["pid"]
os.kill(pid, signal.SIGKILL)
d = wait(lambda: dev() if dev()["restarts"] >= 1 and dev()["state"] == "ready" else None)
check("a browser that died is started again, and the device is ready again", d and not alive(pid), dev())
open(os.path.join(SINKS, "crash"), "w").close()
pid = [e for e in blog() if e["event"] == "start"][-1]["pid"]
os.kill(pid, signal.SIGKILL)
# died after running a while: 1 s, then (still under a minute) 2 s; failing at once: 4 s
d = wait(lambda: dev() if dev()["restarts"] >= 3 else None, 20)
check("one that keeps failing: started again with growing pauses, the error says when", d and d["state"] == "restarting" and "starting it again in 4 s" in (d["error"] or ""), dev())
os.remove(os.path.join(SINKS, "crash"))
d = wait(lambda: dev() if dev()["state"] == "ready" else None, 20)
check("…once it works again, the device is back", d, dev())

# ---- renamed
before = [e["pid"] for e in blog() if e["event"] == "start"][-1]
call("PUT", "/api/spotify/devices", [{"output": "null-1", "name": "Hearth – Den"}])
d = wait(lambda: dev() if dev()["state"] == "ready" and dev()["name"] == "Hearth – Den" else None)
inits = [e for e in blog() if e["event"] == "init"]
check("a new name: the browser starts again under it", d and inits[-1]["name"] == "Hearth – Den" and wait(lambda: not alive(before), 5), (dev(), inits[-1:]))
check("…and the input is named after it", inputs().get(INPUT, {}).get("name") == "Spotify (Hearth – Den)", inputs().get(INPUT))

# ---- logging out and in
pid = [e["pid"] for e in blog() if e["event"] == "start"][-1]
call("DELETE", "/api/spotify/account")
d = wait(lambda: dev() if dev()["state"] == "waiting" else None)
check("logged out: the device waits for the login, its browser is gone", d and wait(lambda: not alive(pid), 5), dev())
check("…its input and sink are gone", wait(lambda: INPUT not in inputs()) and any(a[:1] == ["unload-module"] for a in plog()), plog()[-3:])
login()
d = wait(lambda: dev() if dev()["state"] == "ready" else None)
check("logged in again: the device is back", d, dev())

# ---- removed
pid = [e["pid"] for e in blog() if e["event"] == "start"][-1]
unloads = sum(1 for a in plog() if a[:1] == ["unload-module"])
c, r = call("PUT", "/api/spotify/devices", [])
check("no devices: nothing left running", c == 200 and devices() == [] and wait(lambda: not alive(pid), 5) and wait(lambda: INPUT not in inputs())
      and wait(lambda: sum(1 for a in plog() if a[:1] == ["unload-module"]) > unloads), (devices(), plog()[-2:]))

print(json.dumps({"ok": ok, "fail": fail}))
