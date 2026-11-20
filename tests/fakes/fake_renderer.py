"""Fake UPnP MediaRenderer for testing Hearth: answers SSDP, serves a description, accepts
SOAP (SetAVTransportURI/Play/Stop/Get+SetVolume/SetMute), and pulls the stream URL it is
given, logging what it receives. Never produces sound."""
import json, re, socket, struct, sys, threading, time, urllib.request
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

PORT = 18400
UDN = "uuid:FAKE-RENDERER-0001"
LOG = sys.argv[1]
state = {"volume": 25, "muted": False, "events": []}

def log(**ev):
    ev["t"] = round(time.time(), 3)
    state["events"].append(ev)
    with open(LOG, "w") as f:
        json.dump(state, f)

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
                while not stop.is_set():
                    b = r.read(8192)
                    if not b:
                        break
                    n += len(b)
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
            log(ev="play"); pull(state["uri"])
        elif action == "Stop":
            log(ev="stop")
            if current["stop"]: current["stop"].set()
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

threading.Thread(target=ssdp, daemon=True).start()
log(ev="started")
ThreadingHTTPServer(("127.0.0.1", PORT), H).serve_forever()
