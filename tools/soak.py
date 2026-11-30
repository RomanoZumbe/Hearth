"""The long run (finalization plan, phase 3), driven by tools/soak.sh: a server with silent
virtual outputs and a real hearth-bridge (a virtual sound card and a fake knob on a pty), kept
busy for hours, sampled every minute for leaks and dropouts.

    python3 tools/soak.py URL SERVER_PID ENDPOINT_PORT SECONDS OUTDIR

What it does, at random every few seconds: plays albums and the queue, skips, seeks, pauses and
resumes, changes the volume, groups and ungroups zones (the bridge's card too), switches EQ
presets on and off, turns and presses the fake knob (the knob plugin's events), and adds to and
clears queues. Every minute: the server's and the bridge's memory (RSS), threads and open files,
and the dropouts every output reports (signal path health). At the end: a CSV of the samples,
a summary (JSON) with the growth from the first quarter-hour to the end, and PASS/FAIL lines
for leaks (memory up more than 25 % and 60 MB, threads up more than 20, files up more than 50
from the first quarter hour to the last) and dropouts.
"""
import json, os, random, select, subprocess, sys, time, urllib.error, urllib.request

URL, SPID, EP_PORT, SECS, OUT = sys.argv[1], int(sys.argv[2]), int(sys.argv[3]), float(sys.argv[4]), sys.argv[5]
ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
sys.path.insert(0, os.path.join(ROOT, "tools", "knob"))
random.seed(7)


def call(method, path, body=None):
    data = json.dumps(body).encode() if body is not None else (b"{}" if method != "GET" else None)
    r = urllib.request.Request(URL + path, method=method, data=data, headers={"content-type": "application/json"})
    try:
        with urllib.request.urlopen(r, timeout=20) as res:
            t = res.read()
            return res.status, json.loads(t) if t else None
    except urllib.error.HTTPError as e:
        return e.code, None
    except Exception as e:
        return f"error {e}", None


def proc(pid):
    try:
        st = open(f"/proc/{pid}/status").read()
        rss = int(next(l for l in st.splitlines() if l.startswith("VmRSS")).split()[1]) // 1024
        threads = int(next(l for l in st.splitlines() if l.startswith("Threads")).split()[1])
        fds = len(os.listdir(f"/proc/{pid}/fd"))
        return {"rss_mb": rss, "threads": threads, "fds": fds}
    except Exception:
        return None


def walk(v, key, acc):
    if isinstance(v, dict):
        for k, x in v.items():
            if k == key and isinstance(x, (int, float)):
                acc.append(x)
            else:
                walk(x, key, acc)
    elif isinstance(v, list):
        for x in v:
            walk(x, key, acc)
    return acc


# ---- the real bridge: a virtual sound card (silent) and the fake knob on a pty (its USB
# device), as tests/api/knob.py plays it
import knobctl  # noqa: E402

knob_fd, slave = os.openpty()
rx = knobctl.Receiver()
json.dump([{"port": os.ttyname(slave), "vid": "303a", "pid": "1001", "serial": "SOAK1", "product": "Fake knob"}], open(os.path.join(OUT, "serial.json"), "w"))
json.dump({"outputs": [{"id": "virtual-1", "name": "Bridge DAC"}]}, open(os.path.join(OUT, "bridge-audio.json"), "w"))
benv = dict(os.environ, HEARTH_FAKE_DEVICES=os.path.join(OUT, "bridge-audio.json"), HEARTH_SERIAL_DEVICES=os.path.join(OUT, "serial.json"), HEARTH_CD_DEVICES="")
bridge = subprocess.Popen([os.environ.get("HEARTH_BRIDGE_BIN", os.path.join(ROOT, "target/release/hearth-bridge")), "--server", f"127.0.0.1:{EP_PORT}", "--name", "Soak Pi",
                           "--id", "soakpi", "--state", os.path.join(OUT, "bridge-state.json"), "--no-system-sound", "--no-inputs"],
                          env=benv, stdout=open(os.path.join(OUT, "bridge.log"), "w"), stderr=subprocess.STDOUT)
BPID = bridge.pid
for _ in range(100):
    if any(b.get("id") == "soakpi" and b.get("online") for b in (call("GET", "/api/bridges")[1] or [])):
        break
    time.sleep(0.2)
pl = next((p for p in (call("GET", "/api/plugins")[1] or {}).get("plugins", []) if p["id"] == "knob"), None)
if pl:
    call("PUT", "/api/plugins/knob", {"approve": [x["id"] for x in pl["permissions"]], "enabled": True})
    time.sleep(3)
else:
    print("note: no knob plugin in the plugins folder: the knob's turns go nowhere", flush=True)


def knob_send(msg):
    if knob_fd is None:
        return
    try:
        os.write(knob_fd, knobctl.encode(knobctl.MSG, json.dumps(msg).encode()))
    except OSError:
        pass


def knob_drain():
    """Read what the plugin sent the knob (keeps the pty from filling up)."""
    n = 0
    if knob_fd is None:
        return 0
    while select.select([knob_fd], [], [], 0)[0]:
        try:
            data = os.read(knob_fd, 65536)
        except OSError:
            return n
        n += len(rx.feed(data))
    return n


seq = 0
knob_send({"t": "hello", "proto": 1, "fw": "0.2.0", "id": "soak", "board": "crowpanel-1.46", "w": 360, "h": 360})

albums = call("GET", "/api/albums")[1] or []
presets = call("GET", "/api/eq/presets")[1] or []
if not presets:  # the built-in presets live in the web app: two of our own
    band = lambda kind, f, g: {"kind": kind, "freq": f, "gain_db": g, "q": 0.7, "enabled": True}
    for name, bands in (("Soak warm", [band("low_shelf", 120, 4), band("peak", 3000, -2)]), ("Soak bright", [band("high_shelf", 8000, 3)])):
        call("POST", "/api/eq/presets", {"name": name, "eq": {"enabled": True, "preamp_db": 0, "auto_preamp": True, "bands": bands}})
    presets = call("GET", "/api/eq/presets")[1] or []
outputs = [o for o in (call("GET", "/api/outputs")[1] or []) if o.get("enabled", True)]
print(f"soak: {len(albums)} albums, {len(outputs)} outputs ({', '.join(o['id'] for o in outputs)}), {len(presets)} EQ presets, {SECS / 3600:.1f} h", flush=True)


last_zones_status = None


def zones():
    global last_zones_status
    code, zs = call("GET", "/api/zones")
    last_zones_status = code if not zs else None
    return zs or []


def act():
    """One random action; returns its name."""
    global seq
    zs = zones()
    if not zs:  # name why: an empty list, an HTTP status, or a connection error
        return f"no zones ({'empty' if last_zones_status == 200 else last_zones_status})"
    z = random.choice(zs)
    zid = z["id"]
    r = random.random()
    if r < 0.12:
        a = random.choice(albums)
        call("POST", f"/api/zones/{zid}/queue", {"album_id": a["id"], "mode": "replace"})
        return "play album"
    if r < 0.20:
        a = random.choice(albums)
        call("POST", f"/api/zones/{zid}/queue", {"album_id": a["id"], "mode": random.choice(["append", "next"])})
        return "add to queue"
    if r < 0.32:
        call("POST", f"/api/zones/{zid}/control", {"action": random.choice(["next", "previous"])})
        return "skip"
    if r < 0.40:
        call("POST", f"/api/zones/{zid}/control", {"action": "seek", "position_ms": random.randint(0, 20000)})
        return "seek"
    if r < 0.48:
        call("POST", f"/api/zones/{zid}/control", {"action": random.choice(["pause", "play"])})
        return "pause/play"
    if r < 0.58:
        o = random.choice(z["outputs"])
        call("POST", f"/api/outputs/{urllib.request.quote(o['id'], safe='')}/volume", {"volume": random.randint(5, 60)})
        return "volume"
    if r < 0.68:
        if len(z["outputs"]) > 1:
            call("POST", f"/api/zones/{zid}/ungroup")
            return "ungroup"
        others = [o["id"] for x in zs if x["id"] != zid for o in x["outputs"]]
        if others:
            call("POST", f"/api/zones/{zid}/group", {"outputs": [o["id"] for o in z["outputs"]] + random.sample(others, k=min(len(others), random.randint(1, 2)))})
            return "group"
        return "nothing to group"
    if r < 0.78:
        o = random.choice(z["outputs"])
        enc = urllib.request.quote(o["id"], safe="")
        if presets and random.random() < 0.7:
            p = random.choice(presets)
            call("PUT", f"/api/outputs/{enc}/eq", p.get("eq") or p)
            return "EQ preset"
        call("DELETE", f"/api/outputs/{enc}/eq")
        return "EQ off"
    if r < 0.90:
        seq += 1
        if random.random() < 0.7:
            knob_send({"t": "turn", "steps": random.choice([-2, -1, 1, 2]), "speed": 1, "seq": seq})
            return "knob turn"
        knob_send({"t": "press", "seq": seq})
        return "knob press"
    if r < 0.95:
        call("GET", f"/api/zones/{zid}/sync")
        call("GET", "/api/search?q=tone")
        return "reads"
    if z.get("state") == "stopped":
        call("DELETE", f"/api/zones/{zid}/queue")
        return "clear"
    return "idle"


samples, counts, errors = [], {}, 0
start = time.time()
next_sample = start
csv = open(os.path.join(OUT, "soak.csv"), "w")
csv.write("t_s,server_rss_mb,server_threads,server_fds,bridge_rss_mb,bridge_threads,bridge_fds,dropouts_30s,dropouts_total,playing_zones,actions\n")
while time.time() - start < SECS:
    now = time.time()
    if now >= next_sample:
        s, b = proc(SPID), proc(BPID)
        if s is None:
            print("FAIL the server is gone", flush=True)
            break
        if bridge.poll() is not None:
            print("FAIL the bridge is gone", flush=True)
            break
        zs = zones()
        recent = sum(walk(zs, "recent_dropouts", []))
        total = sum(walk(zs, "dropouts", []))
        playing = sum(1 for z in zs if z.get("state") == "playing")
        row = {"t": round(now - start), "server": s, "bridge": b, "recent_dropouts": recent, "dropouts": total, "playing": playing, "actions": sum(counts.values())}
        samples.append(row)
        csv.write(f"{row['t']},{s['rss_mb']},{s['threads']},{s['fds']},{(b or {}).get('rss_mb', '')},{(b or {}).get('threads', '')},{(b or {}).get('fds', '')},{recent},{total},{playing},{row['actions']}\n")
        csv.flush()
        print(f"{row['t'] // 60:4d} min  server {s['rss_mb']} MB {s['threads']} threads {s['fds']} files  bridge {b and b['rss_mb']} MB  dropouts(30 s) {recent}  playing {playing}", flush=True)
        next_sample += 60
    name = act()
    counts[name] = counts.get(name, 0) + 1
    knob_drain()
    time.sleep(random.uniform(1.5, 6))

# ---- the verdict
ok = fail = 0


def check(name, cond, info=""):
    global ok, fail
    ok, fail = (ok + 1, fail) if cond else (ok, fail + 1)
    print("PASS" if cond else "FAIL", name, "" if cond else info, flush=True)


def growth(who, key):
    early = [x[who][key] for x in samples if x[who] and x["t"] <= 900] or [samples[0][who][key]]
    late = [x[who][key] for x in samples[-15:] if x[who]]
    return max(early), max(late)


summary = {"seconds": round(time.time() - start), "samples": len(samples), "actions": counts}
if len(samples) >= 3:
    for who in ("server", "bridge"):
        if not samples[-1][who]:
            continue
        for key in ("rss_mb", "threads", "fds"):
            summary[f"{who}_{key}"] = growth(who, key)
    e, l = summary["server_rss_mb"]
    check(f"server memory: {e} MB in the first quarter hour, {l} MB at the end", not (l > e * 1.25 and l - e > 60))
    e, l = summary["server_threads"]
    check(f"server threads: {e} → {l}", l - e <= 20)
    e, l = summary["server_fds"]
    check(f"server open files: {e} → {l}", l - e <= 50)
    if "bridge_rss_mb" in summary:
        e, l = summary["bridge_rss_mb"]
        check(f"bridge memory: {e} MB → {l} MB", not (l > e * 1.25 and l - e > 30))
        e, l = summary["bridge_fds"]
        check(f"bridge open files: {e} → {l}", l - e <= 20)
    worst = max(x["recent_dropouts"] for x in samples)
    summary["max_dropouts_30s"] = worst
    summary["samples_with_dropouts"] = sum(1 for x in samples if x["recent_dropouts"])
    check(f"dropouts: {summary['samples_with_dropouts']} of {len(samples)} samples saw any (worst {worst} in 30 s)", summary["samples_with_dropouts"] <= max(1, len(samples) // 20))
else:
    check("enough samples", False, len(samples))
bridge.terminate()
json.dump(summary, open(os.path.join(OUT, "soak-summary.json"), "w"), indent=1)
print(json.dumps(summary), flush=True)
print(json.dumps({"ok": ok, "fail": fail}))
