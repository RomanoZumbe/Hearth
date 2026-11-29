"""Endpoint formats end to end: a real hearth-endpoint (alsa:null, silent) behind a counting TCP
proxy plays the same album as f32, s16 and flac; FLAC must play and use the least traffic."""
import json, os, socket, subprocess, sys, threading, time, urllib.request

B = os.environ.get("HEARTH_URL", "http://127.0.0.1:9350")
EP_PORT = int(os.environ.get("HEARTH_EP_PORT", "19351"))
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
LOG = sys.argv[1] if len(sys.argv) > 1 else "/dev/null"
ok = fail = 0


def check(name, cond, info=""):
    global ok, fail
    ok, fail = (ok + 1, fail) if cond else (ok, fail + 1)
    print("PASS" if cond else "FAIL", name, "" if cond else info, flush=True)


def api(path, body=None):
    r = urllib.request.Request(B + path, data=json.dumps(body).encode() if body is not None else None, headers={"content-type": "application/json"})
    with urllib.request.urlopen(r, timeout=15) as res:
        t = res.read()
        return json.loads(t) if t else None


class Proxy:
    """Forwards one port to the endpoint port and counts bytes server→endpoint."""
    def __init__(self):
        self.down = 0
        self.srv = socket.create_server(("127.0.0.1", 0))
        self.port = self.srv.getsockname()[1]
        threading.Thread(target=self.accept, daemon=True).start()

    def accept(self):
        while True:
            c, _ = self.srv.accept()
            s = socket.create_connection(("127.0.0.1", EP_PORT))
            threading.Thread(target=self.pipe, args=(c, s, False), daemon=True).start()
            threading.Thread(target=self.pipe, args=(s, c, True), daemon=True).start()

    def pipe(self, a, b, count):
        try:
            while d := a.recv(65536):
                if count:
                    self.down += len(d)
                b.sendall(d)
        except OSError:
            pass
        finally:
            a.close(); b.close()


results = {}
for fmt in ("f32", "s16", "flac"):
    px = Proxy()
    log = open(f"{LOG}.{fmt}", "w")
    ep = subprocess.Popen([ROOT + "/target/release/hearth-endpoint", "--server", f"127.0.0.1:{px.port}", "--name", f"Box-{fmt}",
                           "--id", f"box-{fmt}", "--device", "alsa:null", "--format", fmt], stdout=log, stderr=subprocess.STDOUT)
    out = None
    for _ in range(40):
        out = next((o for o in api("/api/outputs") if o["name"] == f"Box-{fmt}"), None)
        if out:
            break
        time.sleep(0.25)
    check(f"{fmt}: endpoint connected", out is not None)
    zone = out["zone_id"]
    time.sleep(1.5)  # clock sync
    api(f"/api/zones/{zone}/queue", {"album_id": 1, "mode": "replace"})
    time.sleep(1.5)
    start, t0 = px.down, time.time()
    time.sleep(4)
    rate = (px.down - start) / (time.time() - t0)
    z = api(f"/api/zones/{zone}")
    # playing and moving on (a slow machine may start a second or two late: measure the advance).
    # The test tracks are short: reaching the track's end or the next track counts as moving on.
    p1 = z["position_ms"]; time.sleep(1.5); z2 = api(f"/api/zones/{zone}")
    dur = (z.get("now_playing") or {}).get("duration_ms") or 0
    moved = z2["position_ms"] - p1 > 1000 or (dur and z2["position_ms"] >= dur - 250) or z2.get("index") != z.get("index")
    check(f"{fmt}: plays", z["state"] == "playing" and p1 > 1000 and moved, (z["state"], p1, z2["position_ms"], dur))
    api(f"/api/zones/{zone}/control", {"action": "stop"})
    ep.terminate(); ep.wait(); log.close()
    text = open(f"{LOG}.{fmt}").read()
    check(f"{fmt}: endpoint decoded everything", "undecodable" not in text and "panicked" not in text, text[-300:])
    results[fmt] = rate
    print(f"  {fmt}: {rate / 1000:.0f} kB/s", flush=True)

check("s16 about half of f32", 0.4 < results["s16"] / results["f32"] < 0.6, results)
check("flac less traffic than s16", results["flac"] < results["s16"] * 0.9, results)
print(json.dumps({"ok": ok, "fail": fail, "kB/s": {k: round(v / 1000) for k, v in results.items()}}))
