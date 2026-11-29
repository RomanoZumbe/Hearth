"""Buffer per speaker (playback fine-tuning plan, phases 1–2): the setting's modes and limits,
the zone's lead from its Hearth outputs (largest in a group, from the next start), a network
speaker getting audio as far ahead as its setting says (tests/fakes/fake_renderer.py), the signal
path, and Auto growing after dropouts. Silent: null outputs and the fake renderer only.
argv: fake renderer state file."""
import json, os, sys, time, urllib.error, urllib.request

B = os.environ.get("HEARTH_URL", "http://127.0.0.1:9350")
STATE = sys.argv[1]
ok = fail = 0


def check(name, cond, info=""):
    global ok, fail
    ok, fail = (ok + 1, fail) if cond else (ok, fail + 1)
    print("PASS" if cond else "FAIL", name, "" if cond else info, flush=True)


def call(method, path, body=None):
    r = urllib.request.Request(B + path, method=method, data=json.dumps(body).encode() if body is not None else None, headers={"content-type": "application/json"})
    try:
        with urllib.request.urlopen(r, timeout=10) as res:
            t = res.read()
            return res.status, (json.loads(t) if t else None)
    except urllib.error.HTTPError as e:
        return e.code, e.read().decode(errors="replace")


api = lambda p: call("GET", p)[1]
put = lambda p, b: call("PUT", p, b)
post = lambda p, b: call("POST", p, b)


def wait(cond, t=10):
    end = time.time() + t
    while time.time() < end:
        v = cond()
        if v:
            return v
        time.sleep(0.2)
    return cond()


fake = lambda: json.load(open(STATE))
events = lambda: [e["ev"] for e in fake()["events"]]

wait(lambda: any(o["kind"] == "upnp" for o in api("/api/outputs")), 15)
outs = api("/api/outputs")
nulls = [o for o in outs if o["kind"] == "null"]
net = next(o for o in outs if o["kind"] == "upnp")
N1, N2 = nulls[0]["id"], nulls[1]["id"]
zone_of = lambda oid: next(o for o in api("/api/outputs") if o["id"] == oid)["zone_id"]
zone = lambda zid: api(f"/api/zones/{zid}")
album = next(a for a in api("/api/albums") if a["title"] == "Long Tones")
q = lambda path: urllib.request.quote(path, safe="")

# ---- the setting
b = api(f"/api/outputs/{q(N1)}/buffer")
check("a sound card's buffer: hearth class, balanced (the config's lead)", b["class"] == "hearth" and b["mode"] == "balanced" and b["ms"] == b["presets"]["balanced"], b)
check("…with presets fast 150 ms / stable 1 s and a reaction time", b["presets"]["fast"] == 150 and b["presets"]["stable"] == 1000 and b["reaction_ms"] == b["ms"] + 500, b)
nb = api(f"/api/outputs/{q(net['id'])}/buffer")
check("a network speaker: network class, balanced 8 s by default, applies at once", nb["class"] == "network" and nb["presets"]["fast"] == 2000 and nb["applies"] == "now", nb)
code, r = put(f"/api/outputs/{q(N1)}/buffer", {"mode": "fast"})
check("set fast: 150 ms", code == 200 and r["ms"] == 150, (code, r))
check("…shown in the outputs list", next(o for o in api("/api/outputs") if o["id"] == N1)["buffer_mode"] == "fast")
check("custom without ms: refused", put(f"/api/outputs/{q(N2)}/buffer", {"mode": "custom"})[0] == 400)
code, r = put(f"/api/outputs/{q(N2)}/buffer", {"mode": "custom", "ms": 5})
check("custom below the limit: kept at 50 ms", code == 200 and r["ms"] == 50, r)
code, r = put(f"/api/outputs/{q(N2)}/buffer", {"mode": "stable"})
check("bad mode: refused", put(f"/api/outputs/{q(N2)}/buffer", {"mode": "lots"})[0] in (400, 422))
check("an unknown speaker: 404", call("GET", "/api/outputs/nope/buffer")[0] == 404)

# ---- the zone's lead
z1 = zone_of(N1)
post(f"/api/zones/{z1}/queue", {"album_id": album["id"], "mode": "replace"})
st = wait(lambda: (zone(z1).get("stream") or {}).get("lead_ms"))
check("a zone of a Fast speaker plays with a 150 ms lead", st == 150, zone(z1).get("stream"))
path = zone(z1).get("signal_path") or {}
steps = [s for o in path.get("outputs", []) for s in o["steps"] if s["kind"] == "buffer"]
check("…and the signal path says so, with the reaction time", any("Fast: 150 ms" in (s.get("detail") or "") and "heard after about 0.7 s" in (s.get("detail") or "") for s in steps), steps)
post(f"/api/zones/{z1}/control", {"action": "stop"})
z2 = zone_of(N2)
post(f"/api/zones/{z1}/group", {"zones": [z2]})
wait(lambda: zone_of(N2) == zone_of(N1))
zg = zone_of(N1)
post(f"/api/zones/{zg}/queue", {"album_id": album["id"], "mode": "replace"})
st = wait(lambda: (zone(zg).get("stream") or {}).get("lead_ms"))
check("grouped with a Stable speaker: the group uses the largest (1 s)", st == 1000, zone(zg).get("stream"))
put(f"/api/outputs/{q(N2)}/buffer", {"mode": "balanced"})
time.sleep(1)
check("a smaller setting doesn't shift the playing stream", (zone(zg).get("stream") or {}).get("lead_ms") == 1000)
post(f"/api/zones/{zg}/control", {"action": "stop"})
time.sleep(0.5)
post(f"/api/zones/{zg}/control", {"action": "play"})
st = wait(lambda: (lambda s: s if s and s != 1000 else None)((zone(zg).get("stream") or {}).get("lead_ms")))
want = max(150, api(f"/api/outputs/{q(N2)}/buffer")["ms"])
check("…it applies from the next start", st == want, (st, want))
post(f"/api/zones/{zg}/control", {"action": "stop"})
post(f"/api/zones/{zg}/ungroup", {})
wait(lambda: zone_of(N1) != zone_of(N2))

# ---- a network speaker gets as much ahead as its setting says
zn = net["zone_id"]
put(f"/api/outputs/{q(net['id'])}/buffer", {"mode": "fast"})
post(f"/api/zones/{zn}/queue", {"album_id": album["id"], "mode": "replace"})
check("the network speaker opened the stream", wait(lambda: "stream_open" in events(), 10), events())
time.sleep(5)
bf = fake().get("buffer", {})
ahead = bf.get("received_secs", 0) - bf.get("since_open", 0)
check("Fast: about 2 s ahead (not 8)", 1.3 <= ahead <= 3.2, bf)
put(f"/api/outputs/{q(net['id'])}/buffer", {"mode": "stable"})
time.sleep(6)
bf = fake().get("buffer", {})
ahead = bf.get("received_secs", 0) - bf.get("since_open", 0)
check("Stable, changed while playing: more ahead at once (over 6 s)", ahead >= 6, bf)
post(f"/api/zones/{zn}/control", {"action": "stop"})

# ---- Auto (phase 2): grows after dropouts, at most once a minute; persists
put(f"/api/outputs/{q(net['id'])}/buffer", {"mode": "auto"})
a = api(f"/api/outputs/{q(net['id'])}/buffer")
check("Auto starts at the low end (2 s)", a["mode"] == "auto" and a["ms"] == 2000 and a["auto"]["history"] == [], a)
if os.environ.get("HEARTH_TEST_AUTO") == "1":
    post(f"/api/zones/{zn}/queue", {"album_id": album["id"], "mode": "replace"})
    wait(lambda: fake().get("transport") == "PLAYING", 10)
    time.sleep(9)
    urllib.request.urlopen("http://127.0.0.1:18400/drop").read()
    grown = wait(lambda: (lambda b: b if b["ms"] > 2000 else None)(api(f"/api/outputs/{q(net['id'])}/buffer")), 30)
    check("a dropout (the speaker gave up): Auto raised to 3 s", grown and grown["ms"] == 3000 and grown["auto"]["history"][-1]["what"] == "raised", grown or api(f"/api/outputs/{q(net['id'])}/buffer"))
    check("…and says why", grown and "dropout" in grown["auto"]["history"][-1]["why"], grown)
    time.sleep(10)
    urllib.request.urlopen("http://127.0.0.1:18400/drop").read()
    time.sleep(15)
    check("another dropout within the minute: not raised again yet", api(f"/api/outputs/{q(net['id'])}/buffer")["ms"] == 3000)
    shrunk = wait(lambda: (lambda b: b if b["ms"] < 3000 else None)(api(f"/api/outputs/{q(net['id'])}/buffer")), 60)
    check("stable playing (time sped up for the test): lowered a step", shrunk and shrunk["auto"]["history"][-1]["what"] == "lowered", api(f"/api/outputs/{q(net['id'])}/buffer"))
    post(f"/api/zones/{zn}/control", {"action": "stop"})

print(json.dumps({"ok": ok, "fail": fail}))
