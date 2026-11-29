"""Room correction plan, part B: the room correction plugin (plugins/roomcorrection, a WASM
backend) on a test server with silent virtual outputs that record their levels.

Checks:
- the plugin's routes are there once it is approved and on;
- the core's limits on its test signal: not without confirming, nothing louder than −20 dBFS
  RMS (refused; at −20 the virtual speaker gets a sweep peaking near −17 dBFS), not on a
  grouped speaker;
- a simulated room: the sweep "recorded" through a known impulse response (a delay, a
  reflection) plus noise, uploaded in parts, analysed: the response matches the room within
  half a dB, the delay is found;
- fitting towards a flat target lowers the error and stays within the limits; applying it puts
  the bands into the speaker's correction (source "measured");
- several positions are averaged; measurements are listed and deleted;
- a USB-mic style live input (the server's system audio, fed by a test command) is recorded by
  the core and analysed; an input that doesn't exist is refused;
- the calibration file is kept and used; a bad one is refused;
- importing Equalizer APO text, and a WAV impulse response uploaded in parts, which lands in the
  speaker's correction as its filter.
"""
import base64, json, math, os, random, struct, sys, time, urllib.error, urllib.request

B = os.environ.get("HEARTH_URL", "http://127.0.0.1:9350")
ok = fail = 0


def check(name, cond, info=""):
    global ok, fail
    ok, fail = (ok + 1, fail) if cond else (ok, fail + 1)
    print("PASS" if cond else "FAIL", name, "" if cond else info, flush=True)


def call(method, p, body=None):
    data = json.dumps(body).encode() if body is not None else None
    r = urllib.request.Request(B + p, method=method, data=data, headers={"content-type": "application/json"})
    try:
        with urllib.request.urlopen(r, timeout=30) as res:
            return res.status, json.loads(res.read() or b"null")
    except urllib.error.HTTPError as e:
        txt = e.read().decode(errors="replace")
        try:
            return e.code, json.loads(txt)
        except Exception:
            return e.code, txt


R = "/api/plugins/roomcorrection/r/"
rc = lambda method, p, body=None: call(method, R + p, body)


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


def pcm16(samples):
    return base64.b64encode(b"".join(struct.pack("<h", max(-32768, min(32767, int(v * 32767)))) for v in samples)).decode()


def unpcm16(b64):
    raw = base64.b64decode(b64)
    return [struct.unpack_from("<h", raw, i)[0] / 32768 for i in range(0, len(raw), 2)]


# ---- on
st, plugins = call("GET", "/api/plugins")
p = next((x for x in plugins.get("plugins", []) if x["id"] == "roomcorrection"), None) if st == 200 else None
check("the plugin is there, off", p is not None and not p["enabled"], plugins)
st, r = call("PUT", "/api/plugins/roomcorrection", {"approve": [x["id"] for x in p["permissions"]], "enabled": True})
check("approved and on", st == 200, r)
info = wait(lambda: (lambda x: x[1] if x[0] == 200 else None)(rc("GET", "info")), 20)
check("its backend answers", info and info["max_level_db"] == -20.0 and info["sweep"]["rate"] == 48000, info)

outs = call("GET", "/api/outputs")[1]
nulls = [o["id"] for o in outs if o["kind"] == "null"]
OUT, OTHER = nulls[0], nulls[1]
zone_of = lambda oid: next(o["zone_id"] for o in call("GET", "/api/outputs")[1] if o["id"] == oid)

# ---- the core's limits
st, r = rc("POST", "measure", {"output": OUT, "channel": "left", "level_db": -30, "confirm": False, "mic": "browser"})
check("not without confirming the level", st == 400 and "confirm" in json.dumps(r), (st, r))
st, r = rc("POST", "measure", {"output": OUT, "channel": "sub", "confirm": True})
check("a channel that doesn't exist is refused", st == 400, (st, r))
call("POST", f"/api/zones/{zone_of(OUT)}/group", {"zones": [zone_of(OTHER)]})
time.sleep(0.5)
st, r = rc("POST", "measure", {"output": OUT, "channel": "left", "level_db": -30, "confirm": True, "mic": "browser"})
check("not on a grouped speaker", st == 400 and "ungroup" in json.dumps(r), (st, r))
call("POST", f"/api/zones/{zone_of(OUT)}/ungroup", {})
wait(lambda: zone_of(OUT) != zone_of(OTHER), 10)

st, r = rc("POST", "measure", {"output": OUT, "channel": "both", "level_db": -10, "confirm": True, "mic": "browser"})
check("louder than −20 dBFS is refused by Hearth", st == 400 and "-20" in json.dumps(r), (st, r))
t0 = time.time_ns()
st, m = rc("POST", "measure", {"output": OUT, "channel": "both", "level_db": -20, "confirm": True, "mic": "browser", "position": 1})
check("a sweep starts at the loudest allowed (−20 dBFS)", st == 200 and m["id"] > 0 and abs(m["sweep_seconds"] - info["sweep"]["seconds"]) < 0.1, (st, m))
z = wait(lambda: (lambda zz: zz if zz["state"] == "playing" else None)(call("GET", f"/api/zones/{zone_of(OUT)}")[1]), 10)
check("…on the speaker's zone, as a test signal", z and z["now_playing"]["title"] == "Measuring sweep", z and z.get("now_playing"))
time.sleep(3)
# the speaker played nothing else in this test: its loudest moment is the sweep's
levels = call("GET", f"/api/test/levels/{OUT}")[1]["levels"]
peaks = [pk for (ns, pk) in levels]
top = max(peaks) if peaks else 0
check("…never above the cap: the sweep peaks at most near −17 dBFS (−20 dBFS RMS)", 0.005 < top <= 0.15, (top, 20 * math.log10(top) if top else None))
call("POST", f"/api/zones/{zone_of(OUT)}/control", {"action": "stop"})

# ---- a simulated room, recorded in this test and uploaded like the browser does
sw = rc("GET", "sweep")[1]
sweep = unpcm16(sw["samples"])
check("the sweep is there: 48 kHz, the length set", sw["rate"] == 48000 and abs(len(sweep) / 48000 - info["sweep"]["seconds"]) < 0.01, (sw["rate"], len(sweep)))
DELAY = 1440  # 30 ms
TAPS = [(0, 0.5), (192, 0.25)]  # the direct sound and a reflection 4 ms later


def record(taps, noise_db=-70, seed=1):
    total = DELAY + len(sweep) + 48000 * 3
    out = [0.0] * total
    for d, g in taps:
        base = DELAY + d
        for i, v in enumerate(sweep):
            out[base + i] += v * g
    rnd = random.Random(seed)
    amp = 10 ** (noise_db / 20)
    return [v + (rnd.random() * 2 - 1) * amp for v in out]


def upload_and_analyse(mid, rec, body=None):
    PART = 192000
    for n, i in enumerate(range(0, len(rec), PART)):
        st, r = rc("POST", f"measure/{mid}/part", {"part": n, "samples": pcm16(rec[i:i + PART])})
        if st != 200:
            return st, r
    return rc("POST", f"measure/{mid}/analyse", body or {})


def truth_db(f, taps):
    re_ = sum(g * math.cos(2 * math.pi * f * d / 48000) for d, g in taps)
    im_ = -sum(g * math.sin(2 * math.pi * f * d / 48000) for d, g in taps)
    return 10 * math.log10(re_ * re_ + im_ * im_)


def smooth(freqs, db, frac):
    half = 0.5 / frac
    out = []
    for f in freqs:
        lo, hi = f * 2 ** -half, f * 2 ** half
        vals = [10 ** (d / 10) for g, d in zip(freqs, db) if lo <= g <= hi and d is not None]
        out.append(10 * math.log10(sum(vals) / len(vals)) if vals else None)
    return out


st, m1 = rc("POST", "measure", {"output": OUT, "channel": "left", "level_db": -30, "confirm": True, "mic": "browser", "position": 1})
check("measuring the left channel", st == 200, (st, m1))
call("POST", f"/api/zones/{zone_of(OUT)}/control", {"action": "stop"})
st, a = upload_and_analyse(m1["id"], record(TAPS))
check("the recording is analysed", st == 200 and a["state"] == "done", (st, a if not isinstance(a, dict) else {k: a.get(k) for k in ("state", "error")}))
check("…the direct sound's delay is found (30 ms)", st == 200 and abs(a["delay_ms"] - 30.0) < 0.2, a.get("delay_ms") if isinstance(a, dict) else a)
check("…well above the noise", st == 200 and a["snr_db"] > 40, a.get("snr_db") if isinstance(a, dict) else a)
if st == 200:
    freqs, db = a["freqs"], a["db"]
    truth = [truth_db(f, TAPS) for f in freqs]
    # the plugin's curve comes smoothed by its setting (1/12 octave): the truth the same way
    ms, ts = smooth(freqs, db, 6), smooth(freqs, smooth(freqs, truth, info["smoothing"]), 6)
    worst = max(abs(x - y) for f, x, y in zip(freqs, ms, ts) if 300 <= f <= 15000 and x is not None and y is not None)
    check("…the response matches the simulated room within ±0.5 dB (300 Hz – 15 kHz, 1/6 octave)", worst < 0.5, worst)

# a second position: the same room, other noise
st, m2 = rc("POST", "measure", {"output": OUT, "channel": "left", "level_db": -30, "confirm": True, "mic": "browser", "position": 2})
call("POST", f"/api/zones/{zone_of(OUT)}/control", {"action": "stop"})
st, a2 = upload_and_analyse(m2["id"], record([(0, 0.45), (240, 0.2)], seed=2))
check("a second position is measured", st == 200 and a2["position"] == 2, (st, a2))
lst = rc("GET", "measurements?output=" + urllib.request.quote(OUT, safe=""))[1]
check("the speaker's measurements are listed", isinstance(lst, list) and {x["id"] for x in lst if x["state"] == "done"} >= {m1["id"], m2["id"]}, lst)

# ---- fitting and applying
st, f = rc("POST", "fit", {"ids": [m1["id"], m2["id"]], "target": {"kind": "flat"}, "options": {"f_lo": 100, "f_hi": 5000, "max_bands": 8, "max_boost_db": 3}})
check("a correction is fitted to the average of both positions", st == 200 and len(f["bands"]) > 0 and f["error_after_db"] < f["error_before_db"] * 0.7, (st, f if not isinstance(f, dict) else {k: f.get(k) for k in ("error_before_db", "error_after_db", "bands")}))
check("…cuts and boosts within the limits", st == 200 and all(-15.0001 <= b["gain_db"] <= 3.0001 and 100 <= b["freq"] <= 5000 for b in f["bands"]), f.get("bands") if isinstance(f, dict) else f)
st, r = rc("POST", "fit", {"ids": [], "target": {"kind": "flat"}})
check("fitting nothing is refused", st == 400, (st, r))
st, r = rc("POST", "apply", {"output": OUT, "bands": [dict(b, channel="left") for b in f["bands"]], "target": "Flat", "measurement_id": m1["id"]})
check("applied", st == 200, (st, r))
c = call("GET", f"/api/outputs/{urllib.request.quote(OUT, safe='')}/correction")[1]
cc = c.get("correction") or {}
check("…the speaker's correction has the bands, for the left channel, measured", len(cc.get("peq", [])) == len(f["bands"]) and all(b["channel"] == "left" for b in cc["peq"]) and cc.get("source") == "measured" and cc.get("target") == "Flat", cc)
check("…and its automatic headroom follows the largest boost", c.get("headroom_db", 0) <= 0, c.get("headroom_db"))
# applying again for the right channel keeps the left one
st, r = rc("POST", "apply", {"output": OUT, "bands": [{"kind": "peak", "freq": 80, "gain_db": -4, "q": 3, "channel": "right"}]})
cc = call("GET", f"/api/outputs/{urllib.request.quote(OUT, safe='')}/correction")[1]["correction"]
check("bands for the other channel are added, the left ones kept", sum(1 for b in cc["peq"] if b["channel"] == "right") == 1 and sum(1 for b in cc["peq"] if b["channel"] == "left") == len(f["bands"]), cc["peq"])

# ---- deleting
st, r = rc("DELETE", f"measurements/{m2['id']}")
check("a measurement is deleted", st == 200 and rc("GET", f"measurements/{m2['id']}")[0] == 404, (st, r))

# ---- a live input (a USB measurement mic on the server or a bridge), recorded by the core
ins = call("GET", "/api/inputs")[1]
ins = ins if isinstance(ins, list) else ins.get("inputs", [])
sysin = next((i for i in ins if not i.get("protected")), None)
check("the server has a live input to record (a test tone)", sysin is not None, ins)
st, r = rc("POST", "measure", {"output": OUT, "channel": "left", "level_db": -30, "confirm": True, "mic": "input:nope"})
check("an input that doesn't exist is refused", st == 400 and "input" in json.dumps(r), (st, r))
if sysin:
    st, m3 = rc("POST", "measure", {"output": OUT, "channel": "left", "level_db": -30, "confirm": True, "mic": "input:" + sysin["id"], "position": 3})
    check("measuring with a live input starts", st == 200, (st, m3))
    st0, r0 = rc("POST", f"measure/{m3['id']}/analyse", {})
    check("…while it records, the analysis waits (202)", st0 == 202 and r0["state"] == "recording", (st0, r0))
    res = wait(lambda: (lambda x: x if x[0] != 202 else None)(rc("POST", f"measure/{m3['id']}/analyse", {})), m3["record_seconds"] + 20)
    # the test input plays a steady tone, not the sweep: analysed, it gives a measurement
    # (meaningless) or a clear refusal, never a hang
    check("…the core's recording reaches the plugin and is analysed", res is not None and res[0] in (200, 422), res)
    call("POST", f"/api/zones/{zone_of(OUT)}/control", {"action": "stop"})

# ---- the calibration file
st, r = rc("PUT", "calibration", {"text": "hello", "name": "x.txt"})
check("a calibration file without points is refused", st == 400, (st, r))
cal = '"Sens Factor =-1.5dB"\n20 0\n1000 0\n2000 -6\n20000 -6\n'
st, r = rc("PUT", "calibration", {"text": cal, "name": "umik.txt"})
check("a calibration file is kept", st == 200 and r["points"] == 4 and r["sensitivity"] == -1.5, (st, r))
st, m4 = rc("POST", "measure", {"output": OUT, "channel": "left", "level_db": -30, "confirm": True, "mic": "browser", "position": 4})
call("POST", f"/api/zones/{zone_of(OUT)}/control", {"action": "stop"})
st, a4 = upload_and_analyse(m4["id"], record(TAPS, seed=3))
if st == 200 and isinstance(a, dict) and a.get("db"):
    i5k = min(range(len(a4["freqs"])), key=lambda i: abs(a4["freqs"][i] - 5000))
    i5k_old = min(range(len(a["freqs"])), key=lambda i: abs(a["freqs"][i] - 5000))
    check("…and used: where the mic is 6 dB down, the result is 6 dB up", a4["calibrated"] == 1 and abs((a4["db"][i5k] - a["db"][i5k_old]) - 6.0) < 0.5, (a4["db"][i5k], a["db"][i5k_old]))
else:
    check("…and used", False, (st, a4))
rc("DELETE", "calibration")

# ---- importing
eq = "Preamp: -4 dB\nFilter 1: ON PK Fc 63 Hz Gain -5.0 dB Q 4.00\nFilter 2: ON LSC Fc 105 Hz Gain 3 dB Q 0.7\nChannel: R\nFilter 3: ON PK Fc 2000 Hz Gain -2 dB Q 1\n"
st, imp = rc("POST", "import/text", {"text": eq})
check("Equalizer APO text is read", st == 200 and len(imp["bands"]) == 3 and imp["preamp_db"] == -4 and imp["bands"][2]["channel"] == "right" and "right" in imp["response"], (st, imp))
st, r = rc("POST", "import/text", {"text": "not a filter"})
check("…text without filters is refused", st == 400, (st, r))
st, r = rc("POST", "apply", {"output": OTHER, "bands": imp["bands"], "imported": True})
cc = call("GET", f"/api/outputs/{urllib.request.quote(OTHER, safe='')}/correction")[1]["correction"]
check("…and applied as imported", st == 200 and len(cc["peq"]) == 3 and cc["source"] == "imported", cc)


def wav_f32(rate, chans):
    frames = max(len(c) for c in chans)
    data = b"".join(struct.pack("<" + "f" * len(chans), *[c[i] if i < len(c) else 0.0 for c in chans]) for i in range(frames))
    return b"RIFF" + struct.pack("<I", 36 + len(data)) + b"WAVEfmt " + struct.pack("<IHHIIHH", 16, 3, len(chans), rate, rate * 4 * len(chans), 4 * len(chans), 32) + b"data" + struct.pack("<I", len(data)) + data


ir = [0.0] * 4096
ir[0] = 0.5
ir[10] = 0.1
wav = wav_f32(48000, [ir, ir])
token = "t" + str(int(time.time()))
for n, i in enumerate(range(0, len(wav), 20000)):
    rc("POST", f"upload/{token}/part", {"part": n, "data": base64.b64encode(wav[i:i + 20000]).decode()})
st, r = rc("POST", "import/fir", {"token": token, "name": "room.wav", "output": OTHER})
check("a WAV impulse response uploaded in parts becomes the speaker's filter", st == 200 and r["channels"] == 2 and r["rate"] == 48000, (st, r))
cc = call("GET", f"/api/outputs/{urllib.request.quote(OTHER, safe='')}/correction")[1]["correction"]
check("…in its correction, the parametric bands kept", (cc.get("fir") or {}).get("name") == "room.wav" and len(cc["peq"]) == 3, cc)
st, r = rc("POST", "import/fir", {"token": "nothing-here", "name": "x.wav", "output": OTHER})
check("…an import without an upload is refused", st == 400, (st, r))

# ---- off
call("PUT", "/api/plugins/roomcorrection", {"enabled": False})
check("switched off: its routes are gone", wait(lambda: rc("GET", "info")[0] != 200, 10), rc("GET", "info"))
cc = call("GET", f"/api/outputs/{urllib.request.quote(OUT, safe='')}/correction")[1]
check("…the corrections it made stay (they belong to the speaker)", len((cc.get("correction") or {}).get("peq", [])) > 0, cc)

print(json.dumps({"ok": ok, "fail": fail}))
