"""HTTPS next to HTTP. Mode "selfsigned": Hearth creates a certificate next to its database;
it verifies for localhost and 127.0.0.1 when trusted, serves the web app, the API and WebSocket
upgrades, keeps its key private, and plain HTTP keeps working. Mode "bad": a broken
certificate only disables HTTPS."""
import json, os, socket, ssl, sys, urllib.request

B = os.environ.get("HEARTH_URL", "http://127.0.0.1:9350")
MODE, PORT = sys.argv[1], int(sys.argv[2])
TLS_DIR = sys.argv[3] if len(sys.argv) > 3 else ""
ok = fail = 0


def check(name, cond, info=""):
    global ok, fail
    ok, fail = (ok + 1, fail) if cond else (ok, fail + 1)
    print("PASS" if cond else "FAIL", name, "" if cond else info, flush=True)


def http_status():
    with urllib.request.urlopen(B + "/api/status", timeout=10) as r:
        return json.loads(r.read())


def https_get(host, path, ctx):
    with urllib.request.urlopen(f"https://{host}:{PORT}{path}", timeout=10, context=ctx) as r:
        return r.status, r.read()


def upgrade(host, path, ctx):
    """Raw WebSocket handshake over TLS; returns the status line."""
    with socket.create_connection(("127.0.0.1", PORT), timeout=10) as raw:
        with ctx.wrap_socket(raw, server_hostname=host) as s:
            s.sendall((f"GET {path} HTTP/1.1\r\nHost: {host}:{PORT}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n"
                       "Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n").encode())
            return s.recv(4096).decode(errors="replace").split("\r\n")[0]


if MODE == "selfsigned":
    st = http_status()
    check("plain HTTP still works and announces the HTTPS port", st.get("https_port") == PORT, st.get("https_port"))
    cert = os.path.join(TLS_DIR, "cert.pem")
    check("certificate created next to the database", os.path.exists(cert) and os.path.exists(os.path.join(TLS_DIR, "key.pem")))
    check("private key readable by the owner only", os.stat(os.path.join(TLS_DIR, "key.pem")).st_mode & 0o777 == 0o600, oct(os.stat(os.path.join(TLS_DIR, "key.pem")).st_mode))
    trusted = ssl.create_default_context(cafile=cert)
    for host in ["localhost", "127.0.0.1"]:
        try:
            code, body = https_get(host, "/api/status", trusted)
            check(f"verifies for {host} once trusted", code == 200 and json.loads(body).get("https_port") == PORT)
        except Exception as e:
            check(f"verifies for {host} once trusted", False, repr(e))
    try:
        https_get("localhost", "/api/status", ssl.create_default_context())
        check("untrusted by default (self-signed)", False)
    except Exception as e:
        check("untrusted by default (self-signed)", "CERTIFICATE_VERIFY_FAILED" in repr(e), repr(e))
    code, body = https_get("localhost", "/", trusted)
    check("serves the web app", code == 200 and b"app.js" in body)
    code, body = https_get("localhost", "/api/zones", trusted)
    check("serves the API", code == 200 and isinstance(json.loads(body), list))
    check("WebSocket upgrade for events", "101" in upgrade("localhost", "/api/ws", trusted), upgrade("localhost", "/api/ws", trusted))
    check("WebSocket upgrade for the browser speaker", "101" in upgrade("localhost", "/api/endpoint", trusted))
    proto = ssl.create_default_context(cafile=cert)
    with socket.create_connection(("127.0.0.1", PORT), timeout=10) as raw, proto.wrap_socket(raw, server_hostname="localhost") as s:
        check("TLS 1.2 or newer", s.version() in ("TLSv1.2", "TLSv1.3"), s.version())
    # a client that gives up during the handshake doesn't take the listener down
    with socket.create_connection(("127.0.0.1", PORT), timeout=5) as raw:
        raw.sendall(b"not tls\r\n\r\n")
    code, _ = https_get("localhost", "/api/status", trusted)
    check("survives a broken handshake", code == 200)
elif MODE == "bad":
    st = http_status()
    check("bad certificate: HTTP keeps working", st.get("library") is not None)
    check("…and no HTTPS port is announced", st.get("https_port") is None, st.get("https_port"))
    try:
        socket.create_connection(("127.0.0.1", PORT), timeout=2).close()
        check("…and nothing listens on the HTTPS port", False)
    except OSError:
        check("…and nothing listens on the HTTPS port", True)

print(json.dumps({"ok": ok, "fail": fail}))
