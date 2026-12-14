import json, sys, time, subprocess, urllib.request, urllib.error, os
B = __import__("os").environ.get("HEARTH_URL", "http://127.0.0.1:9350"); LOG = sys.argv[1]; HEARTH = sys.argv[2]
ok = fail = 0
def check(name, cond, info=""):
    global ok, fail
    if cond: ok += 1; print("PASS", name)
    else: fail += 1; print("FAIL", name, info)
def api(path, body=None):
    req = urllib.request.Request(B + path, data=json.dumps(body).encode() if body is not None else None, method="POST" if body is not None else "GET", headers={"content-type": "application/json"})
    r = urllib.request.urlopen(req, timeout=10); t = r.read()
    return json.loads(t) if t else None
def fake(): return json.load(open(LOG))
def wait(cond, timeout=10):
    end = time.time() + timeout
    while time.time() < end:
        try:
            v = cond()
            if v: return v
        except Exception: pass
        time.sleep(0.3)
    return None
def running(pat): return subprocess.run(["pgrep", "-f", pat], capture_output=True).returncode == 0
FS = 2 ** 23
mpd = wait(lambda: [o for o in api("/api/outputs") if o["kind"] == "mpd"], 15)[0]
zid = next(z["id"] for z in api("/api/zones") if any(o["id"] == mpd["id"] for o in z["outputs"]))
inputs = api("/api/inputs")
check("local input listed", any(i["id"] == "local" for i in inputs), inputs)
api(f"/api/zones/{zid}/input", {"id": "local"})
# past the head start of silence (see below): the tone has been playing a while
def past_head(s): return s if s.get("first_sound_s") is not None and s.get("bytes", 0) > (s["first_sound_s"] + 1) * 288000 + 200000 else None
st = wait(lambda: past_head(fake()["streams"][-1]), 15)
check("local capture reaches MPD zone", st, fake()["streams"][-1:])
if st:
    check("stream 48k/24/2", st["fmt"] == [48000, 24, 2], st["fmt"])
    # a live source can't be sent ahead: the network speaker gets 4 s of silence first, which
    # its buffer holds (so Wi-Fi hiccups don't reach the speakers)
    check("a head start of silence for the network speaker's buffer (4 s)", 3.9 <= st.get("first_sound_s", 0) <= 4.3, st.get("first_sound_s"))
    check("tone at 1/8 FS -3 dB pan (local source)", 0.08 * FS < st["peak"] < 0.1 * FS, st["peak"] / FS)
    b1 = st["bytes"]; time.sleep(3); b2 = fake()["streams"][-1]["bytes"]
    check("real-time rate", 0.85 < (b2 - b1) / 3 / (48000 * 6) < 1.15, (b2 - b1) / 3 / (48000 * 6))
z = api(f"/api/zones/{zid}")
check("zone playing live item", z["state"] == "playing" and z["queue"][0]["source"] == "capture", (z["state"], z["queue"][:1]))
i = next(i for i in api("/api/inputs") if i["id"] == "local")
check("input active, 1 listener", i["active"] and i["listeners"] == 1, i)
check("capture process running", running("^ffmpeg .*sine=frequency=440"))
# endpoint with capture
env = dict(os.environ, HEARTH_CAPTURE_CMD="ffmpeg -loglevel quiet -re -f lavfi -i sine=frequency=1000:sample_rate=48000 -af volume=2 -ac 2 -f s16le -")
ep = subprocess.Popen([HEARTH + "/target/release/hearth-endpoint", "--server", "127.0.0.1:" + __import__("os").environ.get("HEARTH_EP_PORT", "19351"), "--name", "TestBox", "--id", "testbox", "--device", "alsa:null", "--capture"], env=env, stdout=open(sys.argv[3], "w"), stderr=subprocess.STDOUT)
try:
    epin = wait(lambda: next((i for i in api("/api/inputs") if i["id"] == "bi:testbox:system"), None), 10)
    check("endpoint input listed", epin, api("/api/inputs"))
    epzone = next(z["id"] for z in api("/api/zones") if any(o["id"] == "br:testbox:alsa:null" for o in z["outputs"]))
    check("endpoint's own zone blocked", epin and epzone in epin["blocked_zones"], epin)
    try:
        api(f"/api/zones/{epzone}/input", {"id": "bi:testbox:system"}); check("loop refused (409)", False)
    except urllib.error.HTTPError as e:
        msg = json.loads(e.read()).get("error", "")
        check("loop refused (409)", e.code == 409 and "feed back" in msg, (e.code, msg))
    n = len(fake()["streams"])
    api(f"/api/zones/{zid}/input", {"id": "bi:testbox:system"})
    st = wait(lambda: past_head(fake()["streams"][-1]) if len(fake()["streams"]) > n else None, 15)
    check("endpoint capture reaches MPD zone", st, fake()["streams"][-1:])
    if st: check("tone at 2x local level (endpoint source)", 0.16 * FS < st["peak"] < 0.19 * FS, st["peak"] / FS)
    check("local capture stopped after switching", wait(lambda: not running("^ffmpeg .*sine=frequency=440"), 5))
    check("local input inactive", wait(lambda: not next(i for i in api("/api/inputs") if i["id"] == "local")["active"], 5))
    api(f"/api/zones/{zid}/control", {"action": "stop"})
    check("endpoint capture stopped on stop", wait(lambda: not running("^ffmpeg .*sine=frequency=1000"), 5))
    check("endpoint logged stop", wait(lambda: "stopped sending system audio" in open(sys.argv[3]).read(), 5))
    # the same input in two zones
    nz = next(z["id"] for z in api("/api/zones") if any(o["kind"] == "null" for o in z["outputs"]))
    api(f"/api/zones/{zid}/input", {"id": "bi:testbox:system"}); api(f"/api/zones/{nz}/input", {"id": "bi:testbox:system"})
    check("two zones share one capture", wait(lambda: next(i for i in api("/api/inputs") if i["id"] == "bi:testbox:system")["listeners"] == 2, 5))
    check("only one capture process", subprocess.run(["pgrep", "-fc", "^ffmpeg .*sine=frequency=1000"], capture_output=True, text=True).stdout.strip() == "1")
finally:
    ep.terminate(); ep.wait()
check("endpoint input removed on disconnect", wait(lambda: not any(i["id"] == "bi:testbox:system" for i in api("/api/inputs")), 20))
check("zone stops when input goes away", wait(lambda: api(f"/api/zones/{zid}")["state"] != "playing", 25), api(f"/api/zones/{zid}")["state"])
api(f"/api/zones/{nz}/control", {"action": "stop"})
print(json.dumps({"ok": ok, "fail": fail}))
