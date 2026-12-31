#!/usr/bin/env python3
"""A fake Hearth for trying the Android app's access from away in the emulator (silent).

    python3 tests/fakes/fake_hearth_android.py --port 28931 --home 28930 --music DIR

- serves just enough of the API for the phone's own player and downloads: /api/status (with a
  stable id), /api/tracks/{id}/file (Range, throttled so read-ahead takes a while),
  /api/albums/{id}/art, /api/offline/resolve, /api/me/plays, /api/app;
- "/" is a driver page instead of the web app: inside the app it reports the app's state
  (HearthApp.awayStatus/phoneState/offlineState) to POST /_report once a second and runs the
  commands queued with POST /_ctl {"do": "play" | "pause" | "resume" | "offline" | "away" | "reload"};
- the home Wi-Fi: a forwarder on 127.0.0.1:--home (the emulator's 10.0.2.2:home) to this
  server; POST /_ctl {"home": false} closes it (connections included), true opens it again;
- GET /_state: the last report, bytes served through the home forwarder and in total, the plays.

The tracks are the *.wav files in --music (make silent ones with ffmpeg's anullsrc). The test
peer (android/homenet/go/cmd/testpeer) forwards 10.0.2.2:home inside the tunnel to --port, so
"away" the same address reaches this server through WireGuard.
"""
import argparse
import json
import os
import re
import socket
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

STATE = {"report": None, "reports": 0, "plays": [], "served": 0, "home_bytes": 0, "home": True, "requests": []}
COMMANDS = []
LOCK = threading.Lock()
TRACKS = []
ARGS = None

PAGE = """<!doctype html><meta name=viewport content="width=device-width"><title>fake hearth</title>
<body style="background:#16130F;color:#EDE6DC;font:14px sans-serif"><h3>Fake Hearth (away test)</h3><pre id=s></pre>
<script>
const A = window.HearthApp;
const TRACKS = %TRACKS%;
const RESOLVE = %RESOLVE%;
function run(c) {
  if (!A) return;
  if (c.do === "play") A.phonePlay(JSON.stringify(TRACKS), 0);
  if (c.do === "pause") A.phoneControl("pause", 0, "");
  if (c.do === "resume") A.phoneControl("play", 0, "");
  if (c.do === "offline") A.offlineAdd(JSON.stringify(RESOLVE));
  if (c.do === "reload") location.reload();
  if (c.do === "away") A.openAway();
}
async function loop() {
  const rep = { t: Date.now(), app: !!A, away: A ? JSON.parse(A.awayStatus()) : null, phone: A ? JSON.parse(A.phoneState()) : null,
    offline: A ? JSON.parse(A.offlineState()) : null };
  document.getElementById("s").textContent = JSON.stringify(rep, null, 1);
  try {
    const r = await fetch("/_report", { method: "POST", body: JSON.stringify(rep) });
    for (const c of await r.json()) run(c);
  } catch (e) {}
  setTimeout(loop, 1000);
}
loop();
</script>"""


def track_json(i, path):
    size = os.path.getsize(path)
    secs = max(1, (size - 44) // (44100 * 4))
    return {"id": i + 1, "title": f"Silence {i + 1}", "artist": "Fake", "album": "Away test", "album_id": 1, "track_no": i + 1,
            "disc_no": 1, "duration_ms": secs * 1000, "size": size, "version": f"v{size}", "mime": "audio/wav",
            "file": f"/api/tracks/{i + 1}/file"}


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, fmt, *a):
        pass

    def send_json(self, obj, code=200):
        b = json.dumps(obj).encode()
        self.send_response(code)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(b)))
        self.end_headers()
        self.wfile.write(b)

    def body(self):
        n = int(self.headers.get("Content-Length") or 0)
        return self.rfile.read(n) if n else b""

    def do_GET(self):
        p = self.path.split("?")[0]
        with LOCK:
            STATE["requests"] = (STATE["requests"] + [f"GET {p}"])[-50:]
        if p == "/":
            page = PAGE.replace("%TRACKS%", json.dumps(TRACKS)).replace("%RESOLVE%", json.dumps(
                {"albums": [{"id": 1, "title": "Away test", "artist": "Fake", "tracks": TRACKS}], "playlists": []})).encode()
            self.send_response(200)
            self.send_header("Content-Type", "text/html")
            cookie, host = self.headers.get("Cookie") or "", self.headers.get("Host") or ""
            with LOCK:
                STATE["pages"] = (STATE.get("pages", []) + [[host, cookie]])[-20:]
            if "hearth_session=" not in cookie:  # a login that says where it was made
                self.send_header("Set-Cookie", f"hearth_session=from-{host.split(':')[0]}; Path=/; HttpOnly; SameSite=Strict; Max-Age=86400")
            self.send_header("Content-Length", str(len(page)))
            self.end_headers()
            self.wfile.write(page)
        elif p == "/api/status":
            self.send_json({"name": "Hearth", "id": "fake-away-1", "server_name": "Fake", "version": "0.0.0-fake", "auth": False,
                            "users": False, "authorized": True, "library": {"tracks": len(TRACKS)},
                            "http_port": ARGS.home, "away_service": ARGS.away_service})
        elif p == "/api/app":
            self.send_json({"version_code": 0, "version_name": "0.0.0", "url": "/app/hearth.apk"})
        elif p == "/_state":
            with LOCK:
                self.send_json(STATE)
        elif (m := re.fullmatch(r"/api/tracks/(\d+)/file", p)) and 0 < int(m[1]) <= len(TRACKS):
            self.send_track(ARGS.music_files[int(m[1]) - 1])
        elif re.fullmatch(r"/api/albums/\d+/art", p):
            png = bytes.fromhex("89504e470d0a1a0a0000000d4948445200000001000000010806000000"
                                "1f15c4890000000d49444154789c6360606060000000050001a5f645400000000049454e44ae426082")
            self.send_response(200)
            self.send_header("Content-Type", "image/png")
            self.send_header("Content-Length", str(len(png)))
            self.end_headers()
            self.wfile.write(png)
        else:
            self.send_json({"error": "not found"}, 404)

    def send_track(self, path):
        size = os.path.getsize(path)
        start = 0
        m = re.match(r"bytes=(\d+)-", self.headers.get("Range") or "")
        if m:
            start = int(m[1])
        self.send_response(206 if start else 200)
        self.send_header("Content-Type", "audio/wav")
        self.send_header("Accept-Ranges", "bytes")
        self.send_header("Content-Length", str(size - start))
        if start:
            self.send_header("Content-Range", f"bytes {start}-{size - 1}/{size}")
        self.end_headers()
        if self.command == "HEAD":
            return
        rate = ARGS.rate_kb * 1024
        with open(path, "rb") as f:
            f.seek(start)
            while True:
                chunk = f.read(16 * 1024)
                if not chunk:
                    break
                try:
                    self.wfile.write(chunk)
                except OSError:
                    return
                with LOCK:
                    STATE["served"] += len(chunk)
                time.sleep(len(chunk) / rate)

    def do_HEAD(self):
        self.do_GET()

    def do_POST(self):
        p = self.path.split("?")[0]
        data = self.body()
        with LOCK:
            STATE["requests"] = (STATE["requests"] + [f"POST {p}"])[-50:]
        if p == "/_report":
            with LOCK:
                STATE["report"] = json.loads(data or b"null")
                STATE["reports"] += 1
                cmds = COMMANDS[:]
                COMMANDS.clear()
            self.send_json(cmds)
        elif p == "/_ctl":
            c = json.loads(data or b"{}")
            if "home" in c:
                set_home(bool(c["home"]))
            if "do" in c:
                with LOCK:
                    COMMANDS.append({"do": c["do"]})
            self.send_json({"ok": True, "home": STATE["home"]})
        elif p == "/api/me/plays":
            with LOCK:
                STATE["plays"].append(json.loads(data or b"{}"))
            self.send_json({"ok": True})
        elif p == "/api/offline/resolve":
            self.send_json({"albums": [{"id": 1, "title": "Away test", "artist": "Fake", "tracks": TRACKS}], "playlists": []})
        else:
            self.send_json({"error": "not found"}, 404)


# ---- the home Wi-Fi: 127.0.0.1:home → this server, can be switched off

HOME = {"sock": None, "conns": []}


def pipe(a, b, count):
    try:
        while True:
            d = a.recv(65536)
            if not d:
                break
            b.sendall(d)
            if count:
                with LOCK:
                    STATE["home_bytes"] += len(d)
    except OSError:
        pass
    finally:
        for s in (a, b):
            try:
                s.shutdown(socket.SHUT_RDWR)
            except OSError:
                pass


def home_loop(ls):
    while True:
        try:
            c, _ = ls.accept()
        except OSError:
            return
        try:
            u = socket.create_connection(("127.0.0.1", ARGS.port))
        except OSError:
            c.close()
            continue
        HOME["conns"] += [c, u]
        threading.Thread(target=pipe, args=(c, u, False), daemon=True).start()
        threading.Thread(target=pipe, args=(u, c, True), daemon=True).start()


def set_home(up):
    with LOCK:
        STATE["home"] = up
    if up and HOME["sock"] is None:
        ls = socket.socket()
        ls.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        ls.bind(("127.0.0.1", ARGS.home))
        ls.listen(50)
        HOME["sock"] = ls
        threading.Thread(target=home_loop, args=(ls,), daemon=True).start()
    elif not up and HOME["sock"] is not None:
        # shutdown wakes the thread blocked in accept(); close alone would let it take one more
        try:
            HOME["sock"].shutdown(socket.SHUT_RDWR)
        except OSError:
            pass
        HOME["sock"].close()
        HOME["sock"] = None
        for s in HOME["conns"]:
            try:
                s.close()
            except OSError:
                pass
        HOME["conns"] = []


def main():
    global ARGS
    ap = argparse.ArgumentParser()
    ap.add_argument("--port", type=int, default=28931, help="this server (127.0.0.1)")
    ap.add_argument("--home", type=int, default=28930, help="the home Wi-Fi forwarder (127.0.0.1)")
    ap.add_argument("--music", required=True, help="folder with *.wav tracks")
    ap.add_argument("--rate-kb", type=int, default=400, help="track download speed per connection (KiB/s)")
    ap.add_argument("--away-service", help="address of a homenet pairing service the app is told about")
    ARGS = ap.parse_args()
    ARGS.music_files = sorted(os.path.join(ARGS.music, f) for f in os.listdir(ARGS.music) if f.endswith(".wav"))
    TRACKS.extend(track_json(i, p) for i, p in enumerate(ARGS.music_files))
    set_home(True)
    srv = ThreadingHTTPServer(("127.0.0.1", ARGS.port), Handler)
    srv.daemon_threads = True
    print(f"fake hearth on 127.0.0.1:{ARGS.port}, home forwarder on 127.0.0.1:{ARGS.home}, {len(TRACKS)} tracks", flush=True)
    srv.serve_forever()


if __name__ == "__main__":
    main()
