"""Hearth stops on SIGTERM even with connections that never end by themselves.

A network speaker's stream (/stream/..., here the fake UPnP renderer's) never ends, and the
web app's live updates (/api/ws) stay open; graceful shutdown used to wait for the stream
forever, so a restart hung until the process was killed.
argv: the server's pid, its log, the fake renderer's state file."""
import base64, json, os, signal, socket, sys, time, urllib.parse, urllib.request

B = os.environ.get("HEARTH_URL", "http://127.0.0.1:9350")
PID, LOG, STATE = int(sys.argv[1]), sys.argv[2], sys.argv[3]
ok = fail = 0


def check(name, cond, info=""):
    global ok, fail
    ok, fail = (ok + 1, fail) if cond else (ok, fail + 1)
    print("PASS" if cond else "FAIL", name, "" if cond else info, flush=True)


def alive():
    try:
        os.kill(PID, 0)
    except ProcessLookupError:
        return False
    # a zombie (exited, not yet reaped by the shell) counts as gone
    try:
        return open(f"/proc/{PID}/stat").read().split()[2] != "Z"
    except FileNotFoundError:
        return False


def api(path, body=None):
    r = urllib.request.Request(B + path, data=json.dumps(body).encode() if body is not None else None, headers={"content-type": "application/json"})
    with urllib.request.urlopen(r, timeout=10) as res:
        t = res.read()
        return json.loads(t) if t else None


def wait(cond, t):
    end = time.time() + t
    while time.time() < end:
        try:
            if cond():
                return True
        except Exception:
            pass
        time.sleep(0.2)
    return False


events = lambda: [e["ev"] for e in json.load(open(STATE))["events"]]
wait(lambda: any(o["kind"] == "upnp" for o in api("/api/outputs")), 15)
out = next(o for o in api("/api/outputs") if o["kind"] == "upnp")
album = next(a for a in api("/api/albums") if a["title"] == "Long Tones")
api(f"/api/zones/{out['zone_id']}/queue", {"album_id": album["id"], "mode": "replace"})
check("a network speaker plays (its stream is open)", wait(lambda: "stream_open" in events(), 10), events())
time.sleep(1)

u = urllib.parse.urlparse(B)
socks = []
for _ in range(2):  # two open app windows
    s = socket.create_connection((u.hostname, u.port), timeout=5)
    key = base64.b64encode(os.urandom(16)).decode()
    s.sendall((f"GET /api/ws HTTP/1.1\r\nHost: {u.hostname}:{u.port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n"
               f"Sec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\n\r\n").encode())
    head = s.recv(4096).decode(errors="replace")
    socks.append(s)
check("live updates connected (websocket)", all(s.fileno() >= 0 for s in socks) and " 101 " in head, head[:80])

t0 = time.time()
os.kill(PID, signal.SIGTERM)
while alive() and time.time() - t0 < 15:
    time.sleep(0.1)
took = time.time() - t0
check("SIGTERM with open connections: stopped within 6 s", not alive() and took < 6, f"{took:.1f} s, still running: {alive()}")
log = open(LOG, errors="replace").read()
check("…after saving the zones (logged: stopped)", "stopped" in log.split("shutting down")[-1], log[-400:])
print(json.dumps({"ok": ok, "fail": fail}))
