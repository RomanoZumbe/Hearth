"""Fake UPnP MediaRenderer for testing Hearth: answers SSDP, serves a description, accepts
SOAP (SetAVTransportURI/Play/Stop/Get+SetVolume/SetMute), and pulls the stream URL it is
given, logging what it receives. Never produces sound.

It models a device buffer: playback starts once 1 s of audio has arrived and then consumes it
in real time; running dry counts as an underrun (a dropout). GET /stall?secs=N stops reading
for N seconds, like a Wi-Fi stall. GET /drop stops the stream and goes to STOPPED without
asking for it again (a speaker that ran dry and gave up); GET /takeover sets another URI, as
if another app took the speaker over. SSDP (port 1900) only with FAKE_SSDP=1; otherwise add it
via upnp_devices = ["http://127.0.0.1:18400/desc.xml"]."""
import json, os, re, socket, struct, sys, threading, time, urllib.parse, urllib.request
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

PORT = 18400
UDN = "uuid:FAKE-RENDERER-0001"
LOG = sys.argv[1]
state = {"volume": 25, "muted": False, "events": [], "buffer": {}, "transport": "STOPPED", "uri": ""}
stall = {"until": 0.0}
PREBUFFER = 1.0

_save_lock = threading.Lock()

def save():
    """Write the state atomically (readers never see a half-written file). Several threads save
    (the HTTP handler, the stream reader): one at a time, or one could publish another's
    half-written temp file."""
    with _save_lock:
        tmp = LOG + ".tmp"
        with open(tmp, "w") as f:
            json.dump(state, f)
        os.replace(tmp, LOG)

def log(**ev):
    ev["t"] = round(time.time(), 3)
    state["events"].append(ev)
    save()

DESC = f"""<?xml version="1.0"?><root xmlns="urn:schemas-upnp-org:device-1-0">
<device><deviceType>urn:schemas-upnp-org:device:MediaRenderer:1</deviceType>
<friendlyName>Test Renderer</friendlyName><manufacturer>Acme</manufacturer><modelName>Fake 1</modelName>
<UDN>{UDN}</UDN><serviceList>
<service><serviceType>urn:schemas-upnp-org:service:AVTransport:1</serviceType><controlURL>/av</controlURL></service>
<service><serviceType>urn:schemas-upnp-org:service:RenderingControl:1</serviceType><controlURL>/rc</controlURL></service>
</serviceList></device></root>"""

current = {"stop": None}

def pull(url):
    stop = threading.Event()
    if current["stop"]:
        current["stop"].set()
    current["stop"] = stop
    def run():
        t0 = time.time(); n = 0; hdr = b""
        try:
            with urllib.request.urlopen(url, timeout=10) as r:
                ctype = r.headers.get("content-type")
                hdr = r.read(44)
                rate, ch, bits = struct.unpack("<I", hdr[24:28])[0], struct.unpack("<H", hdr[22:24])[0], struct.unpack("<H", hdr[34:36])[0]
                log(ev="stream_open", url=url, ctype=ctype, riff=hdr[:4].decode(), rate=rate, channels=ch, bits=bits)
                peak = 0
                bps = rate * ch * bits // 8
                play_start = None; underruns = 0; min_buf = None; last_log = 0.0
                while not stop.is_set():
                    if time.time() < stall["until"]:
                        time.sleep(0.02)
                    else:
                        b = r.read(8192)
                        if not b:
                            break
                        n += len(b)
                    # device buffer model
                    now = time.time(); recv = n / bps
                    if play_start is None:
                        if recv >= PREBUFFER:
                            play_start = now
                    else:
                        buffered = recv - (now - play_start)
                        if buffered < 0:
                            underruns += 1
                            play_start = now - recv + PREBUFFER  # rebuffer before playing on
                            buffered = -PREBUFFER
                        min_buf = buffered if min_buf is None else min(min_buf, buffered)
                    if now - last_log > 0.25:
                        last_log = now
                        state["buffer"] = {"received_secs": round(recv, 2), "since_open": round(now - t0, 2), "underruns": underruns,
                                           "min_buffer": None if min_buf is None else round(min_buf, 2),
                                           "buffer": None if play_start is None else round(recv - (now - play_start), 2)}
                        save()
                    if time.time() < stall["until"]:
                        continue
                    # track peak sample to prove audio (not silence) flows
                    for i in range(0, min(len(b), 2048) - 1, 2):
                        v = abs(struct.unpack_from("<h", b, i)[0]); peak = max(peak, v)
        except Exception as e:
            log(ev="stream_error", err=str(e))
        log(ev="stream_end", bytes=n, secs=round(time.time() - t0, 2), peak=peak if n else 0, stopped=stop.is_set())
    threading.Thread(target=run, daemon=True).start()

class H(BaseHTTPRequestHandler):
    def log_message(self, *a): pass
    def do_GET(self):
        if self.path.startswith("/reconnect"):
            # Drop the stream and request it again, like a speaker that ran dry or lost Wi-Fi.
            log(ev="reconnect"); pull(state["uri"])
            self.send_response(204); self.end_headers(); return
        if self.path.startswith("/drop"):
            log(ev="drop"); state["transport"] = "STOPPED"
            if current["stop"]: current["stop"].set()
            self.send_response(204); self.end_headers(); return
        if self.path.startswith("/takeover"):
            log(ev="takeover"); state["uri"] = "x-sonos-http:other-app.mp3"; state["transport"] = "PLAYING"
            if current["stop"]: current["stop"].set()
            self.send_response(204); self.end_headers(); return
        if self.path.startswith("/stall"):
            secs = float(urllib.parse.parse_qs(urllib.parse.urlparse(self.path).query).get("secs", ["3"])[0])
            stall["until"] = time.time() + secs
            log(ev="stall", secs=secs)
            self.send_response(204); self.end_headers(); return
        body = DESC.encode()
        self.send_response(200); self.send_header("content-type", "text/xml"); self.send_header("content-length", str(len(body))); self.end_headers(); self.wfile.write(body)
    def do_POST(self):
        data = self.rfile.read(int(self.headers.get("content-length", 0))).decode()
        action = self.headers.get("soapaction", "").strip('"').split("#")[-1]
        out = ""
        if action == "SetAVTransportURI":
            url = re.search(r"<CurrentURI>(.*?)</CurrentURI>", data).group(1).replace("&amp;", "&")
            meta_ok = "DIDL-Lite" in data
            log(ev="set_uri", url=url, didl=meta_ok); state["uri"] = url
        elif action == "Play":
            log(ev="play"); state["transport"] = "PLAYING"; pull(state["uri"])
        elif action == "Stop":
            log(ev="stop"); state["transport"] = "STOPPED"
            if current["stop"]: current["stop"].set()
        elif action == "GetTransportInfo":
            out = f"<CurrentTransportState>{state['transport']}</CurrentTransportState>"
        elif action == "GetMediaInfo":
            out = f"<CurrentURI>{state['uri'].replace('&', '&amp;')}</CurrentURI>"
        elif action == "GetVolume":
            out = f"<CurrentVolume>{state['volume']}</CurrentVolume>"
        elif action == "SetVolume":
            state["volume"] = int(re.search(r"<DesiredVolume>(\d+)<", data).group(1)); log(ev="set_volume", v=state["volume"])
        elif action == "SetMute":
            state["muted"] = re.search(r"<DesiredMute>(\d)<", data).group(1) == "1"
        resp = f'<?xml version="1.0"?><s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/"><s:Body><u:{action}Response xmlns:u="x">{out}</u:{action}Response></s:Body></s:Envelope>'.encode()
        self.send_response(200); self.send_header("content-type", "text/xml"); self.send_header("content-length", str(len(resp))); self.end_headers(); self.wfile.write(resp)

def ssdp():
    s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM, socket.IPPROTO_UDP)
    s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    if hasattr(socket, "SO_REUSEPORT"): s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEPORT, 1)
    s.bind(("", 1900))
    s.setsockopt(socket.IPPROTO_IP, socket.IP_ADD_MEMBERSHIP, struct.pack("4s4s", socket.inet_aton("239.255.255.250"), socket.inet_aton("0.0.0.0")))
    while True:
        data, addr = s.recvfrom(4096)
        if b"M-SEARCH" in data:
            log(ev="msearch", src=f"{addr[0]}:{addr[1]}", renderer=b"MediaRenderer" in data)
        if b"M-SEARCH" in data and b"MediaRenderer" in data:
            resp = (f"HTTP/1.1 200 OK\r\nCACHE-CONTROL: max-age=1800\r\nLOCATION: http://127.0.0.1:{PORT}/desc.xml\r\n"
                    f"ST: urn:schemas-upnp-org:device:MediaRenderer:1\r\nUSN: {UDN}::urn:schemas-upnp-org:device:MediaRenderer:1\r\n\r\n")
            socket.socket(socket.AF_INET, socket.SOCK_DGRAM).sendto(resp.encode(), addr)

if os.environ.get("FAKE_SSDP") == "1":
    threading.Thread(target=ssdp, daemon=True).start()
log(ev="started")
ThreadingHTTPServer(("127.0.0.1", PORT), H).serve_forever()
