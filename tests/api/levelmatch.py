"""Level match plan: matching a Sonos stereo pair's sides by measuring, with the room correction
plugin, against the fake Sonos (no audio is played anywhere).

The test is the phone: for each sweep it "records" the sweep at the loudness the side being
measured has now. That loudness follows the fake's speaker level (Sonos' channel volume) through
a curve that isn't linear in dB, and the right speaker is 3 dB louder by nature. The steps are
the page's: measure left and right, compare, ask for the next levels, set them, measure the
changed side again, until done.

Checks: the plugin sees the pair (and no pair on another speaker); a network speaker's recording
window is longer; the match ends within half a dB, the louder side turned down, the quieter one
left at 100; the levels went to the pair's left speaker as channel volumes, never as its
volume; "back to before" restores them.
argv: the fake Sonos log."""
import base64, json, math, os, random, struct, sys, time, urllib.error, urllib.request

B = os.environ.get("HEARTH_URL", "http://127.0.0.1:9350")
LOG = sys.argv[1]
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
        time.sleep(0.3)
    return None


def pcm16(samples):
    return base64.b64encode(b"".join(struct.pack("<h", max(-32768, min(32767, int(v * 32767)))) for v in samples)).decode()


def unpcm16(b64):
    raw = base64.b64decode(b64)
    return [struct.unpack_from("<h", raw, i)[0] / 32768 for i in range(0, len(raw), 2)]


def events():
    try:
        return json.load(open(LOG)).get("events", [])
    except Exception:
        return []


L, RT = "upnp:RINCON_FAKEA01400", "upnp:RINCON_FAKEB01400"

# ---- the plugin, on
st, plugins = call("GET", "/api/plugins")
p = next((x for x in plugins.get("plugins", []) if x["id"] == "roomcorrection"), None) if st == 200 else None
st, r = call("PUT", "/api/plugins/roomcorrection", {"approve": [x["id"] for x in p["permissions"]], "enabled": True})
info = wait(lambda: (lambda x: x[1] if x[0] == 200 else None)(rc("GET", "info")), 20)
check("the room correction plugin is on", st == 200 and info, (st, r))

# ---- a stereo pair (the fake bonds A left, B right)
wait(lambda: len(call("GET", "/api/sonos/household")[1].get("players", [])) >= 2, 20)
st, r = call("POST", "/api/sonos/pair", {"left": L, "right": RT})
pair = wait(lambda: (lambda x: x if x[0] == 200 and x[1].get("pair") else None)(rc("GET", f"pair?output={L}")), 20)
check("the plugin sees the stereo pair and its levels (100/100)", pair and pair[1]["levels"] == {"left": 100, "right": 100}, pair)
nul = next(o["id"] for o in call("GET", "/api/outputs")[1] if o["kind"] == "null")
st, r = rc("GET", f"pair?output={nul}")
check("…and no pair on another speaker", st == 200 and r["pair"] is None, (st, r))

# ---- the phone: recordings at the loudness the side has now
sw = rc("GET", "sweep")[1]
sweep = unpcm16(sw["samples"])
OFFSET = {"left": 0.0, "right": 3.0}  # the right speaker is 3 dB louder by nature


def curve(level):  # what Sonos' level does, in dB (not linear)
    x = max(level, 1) / 100
    return 40 * math.log10(x) - 6 * (1 - x)


def levels_now():
    return rc("GET", f"pair?output={L}")[1]["levels"]


def record(side, seed):
    gain_db = curve(levels_now()[side]) + OFFSET[side] - 12
    g = 10 ** (gain_db / 20)
    delay = 48000 * 2  # the speaker starts 2 s late, like a Sonos
    out = [0.0] * delay + [v * g for v in sweep] + [0.0] * 48000
    rnd = random.Random(seed)
    return [v + (rnd.random() * 2 - 1) * 3e-4 for v in out]


seed = [0]


def measure(side):
    st, m = rc("POST", "measure", {"output": L, "channel": side, "level_db": -30, "confirm": True, "mic": "browser", "position": 1, "label": "level match", "extra_seconds": 5})
    if st != 200:
        raise RuntimeError(f"measure {side}: {st} {m}")
    measure.last = m
    seed[0] += 1
    rec = record(side, seed[0])
    for n, i in enumerate(range(0, len(rec), 192000)):
        rc("POST", f"measure/{m['id']}/part", {"part": n, "samples": pcm16(rec[i:i + 192000])})
    st, res = rc("POST", f"measure/{m['id']}/analyse", {})
    if st != 200 or res.get("state") != "done":
        raise RuntimeError(f"analyse {side}: {st} {res}")
    return res


before = levels_now()
sides = {"left": measure("left")}
check("a network speaker records longer (sweep + 4 s + 5 s for its late start)", abs(measure.last["record_seconds"] - (info["sweep"]["seconds"] + 9)) < 0.01, measure.last)
sides["right"] = measure("right")
st, c = rc("POST", "levels/compare", {"left": sides["left"]["id"], "right": sides["right"]["id"]})
check("compared: the right side is 3 dB louder", st == 200 and abs(c["diff_db"] + 3.0) < 0.3, (st, c))
st, r = rc("POST", "levels/compare", {"left": sides["right"]["id"], "right": sides["left"]["id"]})
check("…left and right the wrong way round are refused", st == 400, (st, r))

history = [{"left": before["left"], "right": before["right"], "diff_db": c["diff_db"]}]
lv = dict(before)
result = None
for _ in range(8):
    st, n = rc("POST", "levels/next", {"history": history})
    if n["action"] != "try":
        if (n["left"], n["right"]) != (lv["left"], lv["right"]):
            rc("PUT", "pair/levels", {"output": L, "left": n["left"], "right": n["right"]})
        result = n
        break
    side = "left" if n["left"] != lv["left"] else "right"
    st, r = rc("PUT", "pair/levels", {"output": L, "left": n["left"], "right": n["right"]})
    lv = {"left": n["left"], "right": n["right"]}
    sides[side] = measure(side)
    c = rc("POST", "levels/compare", {"left": sides["left"]["id"], "right": sides["right"]["id"]})[1]
    history.append({**lv, "diff_db": c["diff_db"]})
check("the match finished", result and result["action"] == "done", (result, history))
check("…within half a dB, in at most 3 corrections", result and abs(result["diff_db"]) <= 0.6 and len(history) <= 4, history)
now = levels_now()
check("…the louder right side turned down, the left left at 100", now["left"] == 100 and 50 <= now["right"] < 100 and (now["left"], now["right"]) == (result["left"], result["right"]), (now, result))
ev = [e for e in events() if e.get("ev") in ("set_channel_volume", "set_volume")]
check("…set on the pair's left speaker as channel volumes, never as its volume", ev and all(e["ev"] == "set_channel_volume" and e["who"] == "A" and e["channel"] in ("LF", "RF") for e in ev), ev[-6:])
st, r = rc("PUT", "pair/levels", {"output": L, "left": before["left"], "right": before["right"]})
check("back to before", st == 200 and levels_now() == before, (st, r))
st, r = rc("PUT", "pair/levels", {"output": L, "left": 101, "right": 100})
check("levels above 100 are refused", st == 400, (st, r))
print(json.dumps({"ok": ok, "fail": fail}))
