"""Fake web server for plugin backends' HTTP (tests/api/wasmplugins.py): GET /hello answers
"hi"; POST /1/submit-listens acts like ListenBrainz (checks the token header, keeps what was
submitted). GET /fail?n=N makes the next N submissions fail with HTTP 503. Everything it got is
written to the state file. argv: port, state file."""
import json, sys, threading, urllib.parse
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

PORT, STATE = int(sys.argv[1]), sys.argv[2]
state = {"requests": [], "listens": [], "fail": 0}
lock = threading.Lock()


_save_lock = threading.Lock()

def save():
    # one thread at a time (the server is threaded): else one could publish another's half-written file
    import os
    with _save_lock:
        with open(STATE + ".tmp", "w") as f:
            json.dump(state, f)
        os.replace(STATE + ".tmp", STATE)


class H(BaseHTTPRequestHandler):
    def log_message(self, *a):
        pass

    def reply(self, code, body, ctype="application/json"):
        b = body.encode()
        self.send_response(code)
        self.send_header("content-type", ctype)
        self.send_header("content-length", str(len(b)))
        self.end_headers()
        self.wfile.write(b)

    def do_GET(self):
        u = urllib.parse.urlparse(self.path)
        with lock:
            state["requests"].append({"method": "GET", "path": u.path})
            if u.path == "/fail":
                state["fail"] = int(urllib.parse.parse_qs(u.query).get("n", ["1"])[0])
            save()
        if u.path == "/hello":
            return self.reply(200, "hi", "text/plain")
        self.reply(200, "{}")

    def do_POST(self):
        u = urllib.parse.urlparse(self.path)
        body = self.rfile.read(int(self.headers.get("content-length", 0))).decode()
        auth = self.headers.get("authorization", "")
        with lock:
            state["requests"].append({"method": "POST", "path": u.path, "auth": auth})
            if u.path == "/1/submit-listens":
                if state["fail"] > 0:
                    state["fail"] -= 1
                    save()
                    return self.reply(503, '{"error": "busy"}')
                if not auth.startswith("Token "):
                    save()
                    return self.reply(401, '{"error": "no token"}')
                try:
                    j = json.loads(body)
                except ValueError:
                    save()
                    return self.reply(400, '{"error": "not JSON"}')
                for l in j.get("payload", []):
                    state["listens"].append({"type": j.get("listen_type"), "token": auth[6:], **l})
            save()
        self.reply(200, '{"status": "ok"}')


save()
ThreadingHTTPServer(("127.0.0.1", PORT), H).serve_forever()
