"""Signal path: steps and quality per zone/output. Library basic + info (FLAC 44.1/16 mono,
Hi-Res 96/24, MP3, Muse with ReplayGain tags); outputs: 2 virtual, fake Sonos (S1, 48 kHz)."""
import json, os, time, urllib.error, urllib.request

B = os.environ.get("HEARTH_URL", "http://127.0.0.1:9350")
ok = fail = 0


def check(name, cond, info=""):
    global ok, fail
    ok, fail = (ok + 1, fail) if cond else (ok, fail + 1)
    print("PASS" if cond else "FAIL", name, "" if cond else info, flush=True)


def api(path, body=None, method=None):
    r = urllib.request.Request(B + path, data=json.dumps(body).encode() if body is not None else None,
                               method=method or ("POST" if body is not None else "GET"), headers={"content-type": "application/json"})
    with urllib.request.urlopen(r, timeout=10) as res:
        t = res.read()
        return json.loads(t) if t else None


def wait(fn, t=8):
    end = time.time() + t
    while time.time() < end:
        v = fn()
        if v:
            return v
        time.sleep(0.25)
    return fn()


A = wait(lambda: (lambda a: a if {"First Light", "Hi-Res Sampler", "Compressed", "Origin of Symmetry"} <= set(a) else None)({x["title"]: x for x in api("/api/albums")}), 20)
outs = {o["id"]: o for o in api("/api/outputs")}
null1 = "null-1"
sonos = next(o for o in outs.values() if o["kind"] == "upnp")
zone_of = lambda oid: next(z for z in api("/api/zones") if any(o["id"] == oid for o in z["outputs"]))
path = lambda oid: zone_of(oid).get("signal_path")
kinds = lambda steps: [s["kind"] for s in steps]
step = lambda steps, kind: next((s for s in steps if s["kind"] == kind), None)


LABEL = {"First Light": "FLAC", "Compressed": "MP3", "Origin of Symmetry": "FLAC", "Hi-Res Sampler": "FLAC"}


def play(oid, album):
    """Play an album and wait until the path describes it (not the previous track)."""
    api(f"/api/zones/{zone_of(oid)['id']}/queue", {"album_id": A[album]["id"], "mode": "replace"})
    title = api(f"/api/albums/{A[album]['id']}")["tracks"][0]["title"]
    def ready():
        z = zone_of(oid)
        p = z.get("signal_path")
        return p if p and z.get("now_playing", {}).get("title") == title and p["source"][0]["label"] == LABEL[album] else None
    time.sleep(1.2)  # the previous track's path stays until the new audio is heard
    return wait(ready)


# lossless file on a virtual output
p = play(null1, "First Light")
check("FLAC on a virtual output: lossless", p and p["quality"] == "lossless", p)
src = p["source"][0]
check("source step", src["kind"] == "source" and src["label"] == "FLAC" and "44.1 kHz · 16-bit · mono" in src["detail"], src)
o = p["outputs"][0]
check("output step names the device, after its buffer setting", kinds(o["steps"]) == ["buffer", "output"] and o["steps"][-1]["label"] == "Virtual Output 1" and "Balanced: 400 ms" in o["steps"][0]["detail"], o["steps"])

# software volume → high; EQ → enhanced; both → high
api(f"/api/outputs/{null1}/volume", {"volume": 50})
p = wait(lambda: (lambda p: p if p["quality"] == "high" else None)(path(null1)))
v = step(p["outputs"][0]["steps"], "volume") if p else None
check("software volume: high quality", v and v["quality"] == "high" and v["label"].startswith("Volume -"), p)
api(f"/api/outputs/{null1}/volume", {"volume": 100})
api(f"/api/outputs/{null1}/eq", {"enabled": True, "preamp_db": 0, "auto_preamp": False, "bands": [{"kind": "peak", "freq": 1000, "gain_db": 3, "q": 1}]}, "PUT")
p = wait(lambda: (lambda p: p if p["quality"] == "enhanced" else None)(path(null1)))
e = step(p["outputs"][0]["steps"], "eq") if p else None
check("EQ: enhanced", e and e["quality"] == "enhanced" and e["label"] == "EQ · 1 band", p)
check("no clipping at +3 dB", p and not p["clipping"])
api(f"/api/outputs/{null1}/eq", {"enabled": True, "preamp_db": 24, "auto_preamp": False, "bands": []}, "PUT")
# the peak limiter at the chain end catches what the +24 dB preamp pushes over full scale
# (playback fine-tuning plan, phase 3): no clipping, and the limiter step says how hard it worked
lim = wait(lambda: (lambda l: l if l and "caught peaks" in l.get("detail", "") else None)((lambda p: step(p["outputs"][0]["steps"], "limiter") if p else None)(path(null1))), 8)
check("+24 dB preamp: the peak limiter shows up and works", lim and "caught peaks" in lim["detail"], path(null1))
check("…so nothing clips", not path(null1)["clipping"], path(null1))
api(f"/api/outputs/{null1}/eq", method="DELETE")
check("clipping clears", wait(lambda: not path(null1)["clipping"], 6))

# lossy source → low
p = play(null1, "Compressed")
check("MP3: low quality", p and p["quality"] == "low" and p["source"][0]["label"] == "MP3" and "lossy" in p["source"][0]["detail"], p and p["source"])

# ReplayGain from tags → enhanced
api("/api/settings/playback", {"replaygain": {"mode": "track", "preamp_db": 0}}, "PUT")
p = play(null1, "Origin of Symmetry")
rg = step(p["source"], "replaygain") if p else None
check("ReplayGain: enhanced step with dB", rg and rg["quality"] == "enhanced" and rg["label"] == "ReplayGain -7.1 dB" and "track gain" in rg["detail"], p and p["source"])
check("path enhanced", p and p["quality"] == "enhanced")
api("/api/settings/playback", {"replaygain": {"mode": "off", "preamp_db": 0}}, "PUT")

# 96/24 to a Sonos S1 (16-bit, ≤48 kHz): resample + bits, device volume, buffer
p = play(sonos["id"], "Hi-Res Sampler")
s = p["outputs"][0]["steps"] if p else []
check("Sonos: steps in order", kinds(s) == ["volume", "channels", "resample", "bits", "transport", "buffer", "output"], kinds(s))
check("resample 96 → 48 kHz (high)", step(s, "resample") and step(s, "resample")["label"] == "Resample 96 kHz → 48 kHz" and step(s, "resample")["quality"] == "high", step(s, "resample"))
check("24 → 16-bit (high)", step(s, "bits") and step(s, "bits")["label"] == "24 → 16-bit", step(s, "bits"))
check("device volume is information only", step(s, "volume") and step(s, "volume")["quality"] is None and "on the device" in step(s, "volume")["label"])
check("Sonos transport named", step(s, "transport") and step(s, "transport")["label"] == "Sonos stream · WAV 16-bit")
check("path: high quality", p and p["quality"] == "high")
api(f"/api/zones/{zone_of(sonos['id'])['id']}/control", {"action": "stop"})
check("stopped: no signal path", wait(lambda: path(sonos["id"]) is None, 5))

# grouped zone: one branch per output
z1, z2 = zone_of("null-1")["id"], zone_of("null-2")["id"]
api(f"/api/zones/{z1}/group", {"zones": [z2]})
time.sleep(0.5)
p = play("null-1", "First Light")
check("group: a branch per output", p and sorted(o["name"] for o in p["outputs"]) == ["Virtual Output 1", "Virtual Output 2"], p and [o["name"] for o in p["outputs"]])
api(f"/api/outputs/null-2/volume", {"volume": 30})
p = wait(lambda: (lambda p: p if p["quality"] == "high" else None)(path("null-1")))
q = {o["name"]: o["quality"] for o in p["outputs"]} if p else {}
check("per-branch quality; zone takes the worst", q == {"Virtual Output 1": "lossless", "Virtual Output 2": "high"} and p["quality"] == "high", q)
api(f"/api/zones/{z1}/control", {"action": "stop"})
# stop, then the same format again: the zone reports its stream (the player bar's quality chain)
z = zone_of(null1)["id"]
play(null1, "First Light")
check("playing: the zone reports its stream", wait(lambda: zone_of(null1).get("stream")) is not None)
api(f"/api/zones/{z}/control", {"action": "stop"})
wait(lambda: zone_of(null1)["state"] == "stopped" and zone_of(null1).get("stream") is None)
play(null1, "First Light")
st = wait(lambda: (lambda z: z.get("stream") if z["state"] == "playing" else None)(zone_of(null1)))
check("…again after a stop, in the same format", st is not None and st["sample_rate"] == 44100, zone_of(null1).get("stream"))
api(f"/api/zones/{z}/control", {"action": "stop"})
print(json.dumps({"ok": ok, "fail": fail}))
