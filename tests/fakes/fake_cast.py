"""A fake Google Cast device: TLS on PORT (self-signed CERT/KEY), Cast v2 framing, the
Default Media Receiver. LOAD fetches the stream URL and counts bytes. State on HTTP STATUS_PORT."""
import json, os, socket, ssl, struct, threading, urllib.request
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

PORT = int(os.environ.get("PORT", "18009"))
STATUS_PORT = int(os.environ.get("STATUS_PORT", "18010"))
state = {"connections": 0, "launches": 0, "loads": [], "stops": 0, "volume": 0.42, "muted": False, "app": False,
         "player": "IDLE", "content_type": None, "wav_header": None, "bytes": 0, "pings": 0, "pongs": 0}
lock = threading.Lock()


def varint(v):
    out = b""
    while v >= 0x80:
        out += bytes([(v & 0x7F) | 0x80]); v >>= 7
    return out + bytes([v])


def encode(src, dst, ns, payload):
    body = b"\x08\x00"
    for f, s in ((2, src), (3, dst), (4, ns)):
        b = s.encode(); body += bytes([f << 3 | 2]) + varint(len(b)) + b
    p = json.dumps(payload).encode()
    body += b"\x28\x00" + bytes([6 << 3 | 2]) + varint(len(p)) + p
    return struct.pack(">I", len(body)) + body


def decode(b):
    i, out = 0, {}
    while i < len(b):
        key, shift = 0, 0
        while True:
            c = b[i]; i += 1; key |= (c & 0x7F) << shift; shift += 7
            if c < 0x80: break
        if key & 7 == 0:
            while b[i] & 0x80: i += 1
            i += 1
        else:
            n, shift = 0, 0
            while True:
                c = b[i]; i += 1; n |= (c & 0x7F) << shift; shift += 7
                if c < 0x80: break
            out[key >> 3] = b[i:i + n]; i += n
    return out[2].decode(), out[3].decode(), out[4].decode(), json.loads(out[6])


def fetch(url):
    try:
        r = urllib.request.urlopen(url, timeout=10)
        with lock:
            state["content_type"] = r.headers.get("content-type")
        hdr = r.read(44)
        with lock:
            state["wav_header"] = {"channels": struct.unpack("<H", hdr[22:24])[0], "rate": struct.unpack("<I", hdr[24:28])[0],
                                   "bits": struct.unpack("<H", hdr[34:36])[0]}
        while True:
            d = r.read(16384)
            if not d: break
            with lock:
                state["bytes"] += len(d)
    except Exception as e:
        print("fetch ended:", e, flush=True)


def receiver_status(rid):
    apps = [{"appId": "CC1AD845", "displayName": "Default Media Receiver", "sessionId": "sess-1", "transportId": "web-7",
             "namespaces": [{"name": "urn:x-cast:com.google.cast.media"}]}] if state["app"] else []
    return {"type": "RECEIVER_STATUS", "requestId": rid, "status": {"applications": apps,
            "volume": {"level": state["volume"], "muted": state["muted"]}}}


def serve(conn):
    with lock:
        state["connections"] += 1
    buf = b""
    send = lambda src, dst, ns, p: conn.sendall(encode(src, dst, ns, p))
    try:
        while True:
            while len(buf) < 4 or len(buf) < 4 + struct.unpack(">I", buf[:4])[0]:
                d = conn.recv(65536)
                if not d: return
                buf += d
            n = struct.unpack(">I", buf[:4])[0]
            src, dst, ns, p = decode(buf[4:4 + n]); buf = buf[4 + n:]
            t, rid = p.get("type"), p.get("requestId", 0)
            with lock:
                if t == "PING":
                    state["pings"] += 1; send(dst, src, ns, {"type": "PONG"})
                elif t == "PONG":
                    state["pongs"] += 1
                elif t == "GET_STATUS" and dst == "receiver-0":
                    send(dst, src, ns, receiver_status(rid))
                elif t == "LAUNCH":
                    state["launches"] += 1; state["app"] = True; send(dst, src, ns, receiver_status(rid))
                elif t == "SET_VOLUME":
                    if "level" in p["volume"]: state["volume"] = p["volume"]["level"]
                    if "muted" in p["volume"]: state["muted"] = p["volume"]["muted"]
                    send(dst, src, ns, receiver_status(rid))
                elif t == "LOAD" and dst == "web-7":
                    state["loads"].append(p["media"]); state["player"] = "PLAYING"; state["bytes"] = 0
                    threading.Thread(target=fetch, args=(p["media"]["contentId"],), daemon=True).start()
                    send(dst, src, ns, {"type": "MEDIA_STATUS", "requestId": rid, "status": [{"mediaSessionId": 3, "playerState": "PLAYING"}]})
                elif t == "STOP" and dst == "web-7":
                    state["stops"] += 1; state["player"] = "IDLE"
                    send(dst, src, ns, {"type": "MEDIA_STATUS", "requestId": rid, "status": [{"mediaSessionId": 3, "playerState": "IDLE"}]})
    except (OSError, ssl.SSLError, IndexError, KeyError, ValueError) as e:
        print("connection ended:", e, flush=True)
    finally:
        conn.close()


class Status(BaseHTTPRequestHandler):
    def do_GET(self):
        with lock:
            b = json.dumps(state).encode()
        self.send_response(200); self.send_header("content-type", "application/json"); self.end_headers(); self.wfile.write(b)

    def log_message(self, *a):
        pass


ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
ctx.load_cert_chain(os.environ["CERT"], os.environ["KEY"])
threading.Thread(target=ThreadingHTTPServer(("127.0.0.1", STATUS_PORT), Status).serve_forever, daemon=True).start()
srv = socket.create_server(("127.0.0.1", PORT))
print("fake cast on", PORT, flush=True)
while True:
    c, _ = srv.accept()
    try:
        threading.Thread(target=serve, args=(ctx.wrap_socket(c, server_side=True),), daemon=True).start()
    except ssl.SSLError as e:
        print("tls failed:", e, flush=True)
