"""Playback health (plan phases 2+3): a real hearth-endpoint (virtual device: paced like a
sound card, silent) reports its
status; Wi-Fi stalls (a TCP proxy that stops forwarding) cause counted dropouts and a warning;
a fake network speaker re-requesting its stream counts as a stream restart.
argv: fake renderer state file."""
import json, os, socket, subprocess, sys, threading, time, urllib.request

B = os.environ.get("HEARTH_URL", "http://127.0.0.1:9350")
EP_PORT = int(os.environ.get("HEARTH_EP_PORT", "19351"))
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
ok = fail = 0


def check(name, cond, info=""):
    global ok, fail
    ok, fail = (ok + 1, fail) if cond else (ok, fail + 1)
    print("PASS" if cond else "FAIL", name, "" if cond else info, flush=True)


def api(path, body=None):
    r = urllib.request.Request(B + path, data=json.dumps(body).encode() if body is not None else None, headers={"content-type": "application/json"})
    with urllib.request.urlopen(r, timeout=10) as res:
        t = res.read()
        return json.loads(t) if t else None


def wait(fn, t=10):
    end = time.time() + t
    while time.time() < end:
        v = fn()
        if v:
            return v
        time.sleep(0.25)
    return fn()


class Proxy:
    """Forwards to the endpoint port; `stall(secs)` stops forwarding server→endpoint for a while."""
    def __init__(self):
        self.until = 0.0
        self.srv = socket.create_server(("127.0.0.1", 0))
        self.port = self.srv.getsockname()[1]
        threading.Thread(target=self.accept, daemon=True).start()

    def stall(self, secs):
        self.until = time.time() + secs

    def accept(self):
        while True:
            c, _ = self.srv.accept()
            s = socket.create_connection(("127.0.0.1", EP_PORT))
            threading.Thread(target=self.pipe, args=(c, s, False), daemon=True).start()
            threading.Thread(target=self.pipe, args=(s, c, True), daemon=True).start()

    def pipe(self, a, b, down):
        try:
            while d := a.recv(65536):
                while down and time.time() < self.until:
                    time.sleep(0.01)
                b.sendall(d)
        except OSError:
            pass
        finally:
            a.close(); b.close()


px = Proxy()
ep = subprocess.Popen([ROOT + "/target/release/hearth-endpoint", "--server", f"127.0.0.1:{px.port}", "--name", "HealthBox",
                       "--id", "healthbox", "--device", "virtual"], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
try:
    out = wait(lambda: next((o for o in api("/api/outputs") if o["name"] == "HealthBox"), None), 15)
    zone = out["zone_id"]
    album = next(a for a in api("/api/albums") if a["title"] == "Long Tones")
    branch = lambda: next((o for o in ((api(f"/api/zones/{zone}").get("signal_path") or {}).get("outputs") or []) if o["name"] == "HealthBox"), None)
    health = lambda: (branch() or {}).get("health") or {}
    time.sleep(1.5)  # clock sync
    api(f"/api/zones/{zone}/queue", {"album_id": album["id"], "mode": "replace"})

    # phase 2: the endpoint reports its status
    h = wait(lambda: (lambda h: h if "buffered_ms" in h and "sync_error_ms" in h else None)(health()), 10)
    check("endpoint reports buffer and sync error", h and h["buffered_ms"] > 0 and abs(h["sync_error_ms"]) < 20, h)
    check("latency reported by the device", h and "latency_ms" in h, h)
    check("no dropouts while all is well", h and h["dropouts"] == 0 and h["recent_dropouts"] == 0 and "warning" not in h, h)

    # phase 3: a Wi-Fi stall longer than the endpoint's buffer
    px.stall(1.2)
    h = wait(lambda: (lambda h: h if h.get("dropouts", 0) >= 1 else None)(health()), 8)
    check("stall counted as dropout", h and h["dropouts"] >= 1 and h["dropout_ms"] > 100 and h["recent_dropouts"] >= 1, h)
    sp = api(f"/api/zones/{zone}")["signal_path"]
    check("zone shows recent dropouts", sp["recent_dropouts"] >= 1)
    check("quality rating unaffected", sp["quality"] == "lossless", sp["quality"])
    for _ in range(3):
        time.sleep(2.5)
        px.stall(1.2)
    h = wait(lambda: (lambda h: h if h.get("warning") else None)(health()), 8)
    check("frequent dropouts: warning with advice", h and "lead_ms" in h["warning"] and api(f"/api/zones/{zone}")["signal_path"]["warning"], h)

    # totals start again with the next playback (once the last stall's late audio has passed:
    # the endpoint reports its health every 2 s on its own, so the warning can come early)
    time.sleep(3)
    api(f"/api/zones/{zone}/queue", {"album_id": album["id"], "mode": "replace"})
    h = wait(lambda: (lambda h: h if h.get("dropouts") == 0 and "buffered_ms" in h else None)(health()), 8)
    check("new playback: totals reset", h and h["dropouts"] == 0, (h, health()))
    api(f"/api/zones/{zone}/control", {"action": "stop"})
finally:
    ep.terminate(); ep.wait()

# network speaker: the device requesting the stream again
STATE = sys.argv[1]
ren = wait(lambda: next((o for o in api("/api/outputs") if o["kind"] == "upnp"), None), 15)
rz = ren["zone_id"]
api(f"/api/zones/{rz}/queue", {"album_id": album["id"], "mode": "replace"})
rhealth = lambda: ((api(f"/api/zones/{rz}").get("signal_path") or {}).get("outputs") or [{}])[0].get("health") or {}
check("network speaker: no restarts at first", wait(lambda: rhealth().get("interruptions") == 0, 8), rhealth())
time.sleep(6)  # more than 5 s of audio served
urllib.request.urlopen("http://127.0.0.1:18400/reconnect").read()
h = wait(lambda: (lambda h: h if h.get("interruptions", 0) >= 1 else None)(rhealth()), 6)
check("stream restart counted", h and h["interruptions"] == 1 and h["recent_interruptions"] == 1, h)
time.sleep(1)
urllib.request.urlopen("http://127.0.0.1:18400/reconnect").read()
h = wait(lambda: (lambda h: h if h.get("warning") else None)(rhealth()), 6)
check("repeated restarts: warning about network_buffer_ms", h and "network_buffer_ms" in h["warning"], h)
api(f"/api/zones/{rz}/control", {"action": "stop"})
print(json.dumps({"ok": ok, "fail": fail}))
