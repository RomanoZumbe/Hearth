"""Access key: the API, WebSocket and endpoints need it; streams and the web UI stay open."""
import json, os, socket, subprocess, sys, time, urllib.error, urllib.request

B = os.environ.get("HEARTH_URL", "http://127.0.0.1:9350")
KEY = os.environ["HEARTH_TEST_KEY"]
ROOT = sys.argv[1]
EP_PORT = os.environ.get("HEARTH_EP_PORT", "19352")
ok = fail = 0


def check(name, cond, info=""):
    global ok, fail
    if cond:
        ok += 1
        print("PASS", name)
    else:
        fail += 1
        print("FAIL", name, info)


def req(path, method="GET", body=None, headers=None):
    r = urllib.request.Request(B + path, data=json.dumps(body).encode() if body is not None else None, method=method,
                               headers={"content-type": "application/json", **(headers or {})})
    try:
        res = urllib.request.urlopen(r, timeout=10)
        return res.status, res.read(), res.headers
    except urllib.error.HTTPError as e:
        return e.code, e.read(), e.headers


bearer = {"authorization": f"Bearer {KEY}"}
check("API without key: 401", req("/api/zones")[0] == 401)
check("API with wrong key: 401", req("/api/zones", headers={"authorization": "Bearer nope"})[0] == 401)
check("API with bearer key: 200", req("/api/zones", headers=bearer)[0] == 200)
check("API with cookie: 200", req("/api/zones", headers={"cookie": f"x=1; hearth_key={KEY}"})[0] == 200)
check("API with ?key=: 200", req(f"/api/zones?key={KEY}")[0] == 200)
st = json.loads(req("/api/status")[1])
check("status without key is minimal", st.get("auth") is True and st.get("authorized") is False and st.get("library") is None, st)
check("status with key is full", json.loads(req("/api/status", headers=bearer)[1]).get("library") is not None)
code, _, _ = req("/api/login", "POST", {"key": "wrong"})
check("login with wrong key: 401", code == 401)
code, _, h = req("/api/login", "POST", {"key": KEY})
cookie = h.get("set-cookie", "")
check("login sets HttpOnly cookie", code == 204 and f"hearth_key={KEY}" in cookie and "HttpOnly" in cookie and "SameSite=Strict" in cookie, cookie)
code, _, h = req("/api/logout", "POST")
check("logout clears cookie", code == 204 and "Max-Age=0" in h.get("set-cookie", ""))
check("web UI open", req("/")[0] == 200 and req("/app.js")[0] == 200)
check("stream URLs open (renderers can't log in)", req("/stream/0-unknown.wav")[0] == 200)


def ws_status(extra=""):
    host, port = B.split("//")[1].split(":")
    s = socket.create_connection((host, int(port)), timeout=5)
    s.sendall(("GET /api/ws HTTP/1.1\r\nHost: x\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n"
               "Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n" + extra + "\r\n").encode())
    line = s.recv(200).decode(errors="replace").split("\r\n")[0]
    s.close()
    return line


check("WebSocket without key refused", " 401 " in ws_status(), ws_status())
check("WebSocket with cookie accepted", " 101 " in ws_status(f"Cookie: hearth_key={KEY}\r\n"), ws_status(f"Cookie: hearth_key={KEY}\r\n"))


def endpoints():
    return [o["name"] for o in json.loads(req("/api/outputs", headers=bearer)[1]) if o["kind"] == "endpoint"]


def run_endpoint(*extra):
    return subprocess.Popen([ROOT + "/target/release/hearth-endpoint", "--server", f"127.0.0.1:{EP_PORT}", "--name", "KeyBox",
                             "--id", "keybox", "--device", "alsa:null", *extra], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                            env={k: v for k, v in os.environ.items() if k != "HEARTH_KEY"})


ep = run_endpoint()
time.sleep(3)
check("endpoint without key rejected", "KeyBox" not in endpoints(), endpoints())
ep.terminate(); ep.wait()
ep = run_endpoint("--key", KEY)
for _ in range(20):
    if "KeyBox" in endpoints():
        break
    time.sleep(0.3)
check("endpoint with --key accepted", "KeyBox" in endpoints(), endpoints())
ep.terminate(); ep.wait()
print(json.dumps({"ok": ok, "fail": fail}))
