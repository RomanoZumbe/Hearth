"""Fake Sonos household for testing Hearth (no audio is produced).

A: "Fake Living"  coordinator, with C grouped to it (a stray the zone doesn't include)
B: "Fake Kitchen" standalone
C: "Fake Den"     visible, but does NOT answer SSDP (must be found via topology Location)
D: "Fake Sub"     invisible bonded speaker (must be skipped)
"""
import json, os, re, socket, struct, sys, threading, time, urllib.request
# Playback clock for Hearth's own stream (group sync tests): "playing" starts
# FAKE_SONOS_DELAY_MS after the first bytes and runs FAKE_SONOS_PPM fast; RelTime (whole
# seconds) comes from that clock, and a "zero" event logs when position 0 was "heard".
DELAY = float(os.environ.get("FAKE_SONOS_DELAY_MS", "2300")) / 1000
PPM = float(os.environ.get("FAKE_SONOS_PPM", "0"))
zero = {}
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

LOG = sys.argv[1]
lock = threading.Lock()
events = []
P = {"A": 18501, "B": 18502, "C": 18503, "D": 18504}
NAME = {"A": "Fake Living", "B": "Fake Kitchen", "C": "Fake Den", "D": "Fake Sub"}
coord = {"A": "A", "B": "B", "C": "A", "D": "A"}   # current coordinator of each player
volume = {k: 20 for k in P}
chvol = {k: {} for k in P}   # channel volumes (LF, RF), 100 when never set
uri = {}
pair = {"map": None, "left": None, "right": None}
queue = {k: [] for k in "ABCD"}
cur = {k: {"track": 1, "state": "STOPPED", "pos": 0} for k in "ABCD"}
rid = lambda k: f"RINCON_FAKE{k}01400"

def log(**ev):
    with lock:
        ev["t"] = round(time.time(), 3)
        events.append(ev)
        json.dump({"events": events, "coord": coord, "volume": volume}, open(LOG, "w"))

def desc(k):
    return f"""<?xml version="1.0"?><root xmlns="urn:schemas-upnp-org:device-1-0"><device>
<deviceType>urn:schemas-upnp-org:device:ZonePlayer:1</deviceType><friendlyName>127.0.0.1 - Sonos Fake</friendlyName>
<manufacturer>Sonos, Inc.</manufacturer><modelName>Sonos Fake</modelName><UDN>uuid:{rid(k)}</UDN><roomName>{NAME[k]}</roomName>
<serviceList><service><serviceType>urn:schemas-upnp-org:service:ZoneGroupTopology:1</serviceType><controlURL>/ZoneGroupTopology/Control</controlURL></service>
<service><serviceType>urn:schemas-upnp-org:service:DeviceProperties:1</serviceType><controlURL>/DeviceProperties/Control</controlURL></service></serviceList>
<deviceList><device><deviceType>urn:schemas-upnp-org:device:MediaRenderer:1</deviceType><UDN>uuid:{rid(k)}_MR</UDN>
<manufacturer>Sonos, Inc.</manufacturer><modelName>Sonos Fake</modelName><serviceList>
<service><serviceType>urn:schemas-upnp-org:service:RenderingControl:1</serviceType><controlURL>/MediaRenderer/RenderingControl/Control</controlURL></service>
<service><serviceType>urn:schemas-upnp-org:service:AVTransport:1</serviceType><controlURL>/MediaRenderer/AVTransport/Control</controlURL></service>
</serviceList></device></deviceList></device></root>"""

def zone_state():
    out = "<ZoneGroupState><ZoneGroups>"
    for c in sorted(set(coord[k] for k in "ABC")):
        out += f'<ZoneGroup Coordinator="{rid(c)}" ID="{rid(c)}:1">'
        for k in "ABCD":
            if coord[k] != c:
                continue
            inv = ' Invisible="1"' if k == "D" or k == pair["right"] else ""
            cms = f' ChannelMapSet="{pair["map"]}"' if pair["map"] and k in (pair["left"], pair["right"]) else ""
            name = NAME[pair["left"]] if k == pair["right"] else NAME[k]
            out += f'<ZoneGroupMember UUID="{rid(k)}" Location="http://127.0.0.1:{P[k]}/xml/device_description.xml" ZoneName="{name}" SWGen="1"{inv}{cms}/>'
        out += "</ZoneGroup>"
    return out + "</ZoneGroups></ZoneGroupState>"

def esc(s): return s.replace("&", "&amp;").replace("<", "&lt;").replace(">", "&gt;")

def pull(k, url):
    def run():
        n = 0; peak = 0
        try:
            req = urllib.request.Request(url, headers={"Range": "bytes=0-"})
            with urllib.request.urlopen(req, timeout=10) as r:
                h = r.read(44)
                zero[k] = (url, time.time() + DELAY)
                log(ev="zero", who=k, zero_unix=zero[k][1])
                log(ev="stream_open", who=k, status=r.status, content_length=r.headers.get("content-length"),
                    content_range=r.headers.get("content-range"), accept_ranges=r.headers.get("accept-ranges"),
                    chunked=r.headers.get("transfer-encoding"), rate=struct.unpack("<I", h[24:28])[0],
                    bits=struct.unpack("<H", h[34:36])[0])
                rate_, bits_ = struct.unpack("<I", h[24:28])[0], struct.unpack("<H", h[34:36])[0]
                ch_ = struct.unpack("<H", h[22:24])[0]
                bps = bits_ // 8; rest = b""; pos = 0; found = False
                while uri.get(k) == url:
                    b = r.read(8192)
                    if not b: break
                    n += len(b)
                    if not found:
                        d = rest + b; usable = len(d) - len(d) % bps; rest = d[usable:]
                        i = next((i for i in range(0, usable, bps) if abs(int.from_bytes(d[i:i+bps], "little", signed=True)) > (1 << (8 * bps - 13))), None)
                        if i is not None:
                            found = True
                            log(ev="first_sound", who=k, secs=((pos + i) // (bps * ch_)) / rate_)
                        pos += usable
                    for i in range(0, min(len(b), 1024) - 1, 2):
                        peak = max(peak, abs(struct.unpack_from("<h", b, i)[0]))
        except Exception as e:
            log(ev="stream_error", who=k, err=str(e))
        log(ev="stream_end", who=k, bytes=n, peak=peak)
    threading.Thread(target=run, daemon=True).start()

def handler_for(k):
    class H(BaseHTTPRequestHandler):
        def log_message(self, *a): pass
        def reply(self, body, ctype="text/xml"):
            b = body.encode(); self.send_response(200); self.send_header("content-type", ctype)
            self.send_header("content-length", str(len(b))); self.end_headers(); self.wfile.write(b)
        def do_GET(self):
            self.reply(desc(k))
        def do_POST(self):
            data = self.rfile.read(int(self.headers.get("content-length", 0))).decode()
            action = self.headers.get("soapaction", "").strip('"').split("#")[-1]
            out = ""
            if action == "GetZoneGroupState":
                out = f"<ZoneGroupState>{esc(zone_state())}</ZoneGroupState>"
            elif action == "GetVolume":
                ch = (re.search(r"<Channel>(\w+)<", data) or [None, "Master"])[1]
                out = f"<CurrentVolume>{volume[k] if ch == 'Master' else chvol[k].get(ch, 100)}</CurrentVolume>"
            elif action == "SetVolume":
                ch = (re.search(r"<Channel>(\w+)<", data) or [None, "Master"])[1]
                v = int(re.search(r"<DesiredVolume>(\d+)<", data).group(1))
                if ch == "Master":
                    volume[k] = v; log(ev="set_volume", who=k, v=v)
                else:  # a channel's volume (LF/RF: a stereo pair's sides)
                    chvol[k][ch] = v; log(ev="set_channel_volume", who=k, channel=ch, v=v)
            elif action == "SetAVTransportURI":
                u = re.search(r"<CurrentURI>(.*?)</CurrentURI>", data).group(1).replace("&amp;", "&")
                uri[k] = u
                if u.startswith("x-rincon:"):
                    target = [x for x in P if rid(x) == u[9:]][0]
                    coord[k] = target
                else:
                    coord[k] = k
                log(ev="set_uri", who=k, uri=u)
            elif action == "Play":
                log(ev="play", who=k); cur[k]["state"] = "PLAYING"
                if uri.get(k, "").startswith("http"): pull(k, uri[k])
            elif action == "Stop":
                log(ev="stop", who=k); cur[k]["state"] = "STOPPED"; uri[k] = uri.get(k) if (uri.get(k) or "").startswith("x-rincon-queue") else None
            elif action == "RemoveAllTracksFromQueue":
                queue[k] = []; log(ev="clear_queue", who=k)
            elif action == "AddURIToQueue":
                u = re.search(r"<EnqueuedURI>(.*?)</EnqueuedURI>", data).group(1)
                meta = re.search(r"<EnqueuedURIMetaData>(.*?)</EnqueuedURIMetaData>", data, re.S).group(1)
                svc = re.search(r"Svc(\d+)-0-Token", meta.replace("&amp;", "&"))
                svc = svc.group(1) if svc else None
                # pretend only the regional Spotify number 3079 is linked in this household
                if "spotify" in u and svc == "2311":
                    self.send_response(500); self.send_header("content-type","text/xml"); self.end_headers()
                    self.wfile.write(b'<s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/"><s:Body><s:Fault><detail><UPnPError><errorCode>800</errorCode></UPnPError></detail></s:Fault></s:Body></s:Envelope>')
                    log(ev="enqueue_rejected", who=k, svc=svc); return
                queue[k] = ["t1", "t2", "t3"] if "album" in u else ["t1"]
                log(ev="enqueue", who=k, uri=u, svc=svc)
                out = f"<FirstTrackNumberEnqueued>1</FirstTrackNumberEnqueued><NumTracksAdded>{len(queue[k])}</NumTracksAdded>"
            elif action == "Seek":
                unit = re.search(r"<Unit>(.*?)</Unit>", data).group(1); target = re.search(r"<Target>(.*?)</Target>", data).group(1)
                if unit == "TRACK_NR": cur[k]["track"] = int(target); cur[k]["pos"] = 0
                else: h, m, sec = map(int, target.split(":")); cur[k]["pos"] = h * 3600 + m * 60 + sec
                log(ev="seek", who=k, unit=unit, target=target)
            elif action in ("Next", "Previous", "Pause"):
                if action == "Next": cur[k]["track"] += 1
                if action == "Previous": cur[k]["track"] = max(1, cur[k]["track"] - 1)
                if action == "Pause": cur[k]["state"] = "PAUSED_PLAYBACK"
                log(ev=action.lower(), who=k)
            elif action == "GetPositionInfo":
                z = zero.get(k)
                if z and uri.get(k) == z[0] and cur[k]["state"] == "PLAYING":
                    # Hearth's stream: position from the playback clock
                    cur[k]["pos"] = max(0, int((time.time() - z[1]) * (1 + PPM * 1e-6)))
                elif cur[k]["state"] == "PLAYING": cur[k]["pos"] += 1
                c = cur[k]; secs = c["pos"]
                didl = f'<DIDL-Lite xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:upnp="urn:schemas-upnp-org:metadata-1-0/upnp/" xmlns="urn:schemas-upnp-org:metadata-1-0/DIDL-Lite/"><item><dc:title>Speaker Track {c["track"]}</dc:title><dc:creator>Speaker Artist</dc:creator><upnp:album>Speaker Album</upnp:album><upnp:albumArtURI>/getaa?s=1&amp;u=x</upnp:albumArtURI></item></DIDL-Lite>'
                out = f"<Track>{c['track']}</Track><TrackDuration>0:04:00</TrackDuration><TrackMetaData>{esc(didl)}</TrackMetaData><RelTime>0:{secs//60:02d}:{secs%60:02d}</RelTime>"
            elif action == "GetTransportInfo":
                out = f"<CurrentTransportState>{cur[k]['state']}</CurrentTransportState>"
            elif action == "GetMediaInfo":
                out = f"<CurrentURI>{esc(uri.get(k) or '')}</CurrentURI>"
            elif action == "CreateStereoPair":
                m = re.search(r"<ChannelMapSet>(.*?)</ChannelMapSet>", data).group(1)
                left = [x for x in P if rid(x) + ":LF,LF" in m][0]; right = [x for x in P if rid(x) + ":RF,RF" in m][0]
                pair.update(map=m, left=left, right=right); coord[right] = left
                log(ev="create_pair", who=k, map=m)
            elif action == "SeparateStereoPair":
                m = re.search(r"<ChannelMapSet>(.*?)</ChannelMapSet>", data).group(1)
                log(ev="separate_pair", who=k, map=m)
                if pair["right"]: coord[pair["right"]] = pair["right"]
                pair.update(map=None, left=None, right=None)
            elif action == "BecomeCoordinatorOfStandaloneGroup":
                coord[k] = k; log(ev="standalone", who=k)
            self.reply(f'<?xml version="1.0"?><s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/"><s:Body><u:{action}Response xmlns:u="x">{out}</u:{action}Response></s:Body></s:Envelope>')
    return H

for k, port in P.items():
    srv = ThreadingHTTPServer(("127.0.0.1", port), handler_for(k))
    threading.Thread(target=srv.serve_forever, daemon=True).start()

def ssdp():
    s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM, socket.IPPROTO_UDP)
    s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    if hasattr(socket, "SO_REUSEPORT"): s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEPORT, 1)
    s.bind(("", 1900))
    s.setsockopt(socket.IPPROTO_IP, socket.IP_ADD_MEMBERSHIP, struct.pack("4s4s", socket.inet_aton("239.255.255.250"), socket.inet_aton("0.0.0.0")))
    log(ev="ssdp_ready")
    while True:
        data, addr = s.recvfrom(4096)
        if b"M-SEARCH" in data and b"MediaRenderer" in data:
            for k in "ABD":   # C deliberately silent
                resp = (f"HTTP/1.1 200 OK\r\nLOCATION: http://127.0.0.1:{P[k]}/xml/device_description.xml\r\n"
                        f"ST: urn:schemas-upnp-org:device:MediaRenderer:1\r\nUSN: uuid:{rid(k)}::urn:schemas-upnp-org:device:MediaRenderer:1\r\n\r\n")
                socket.socket(socket.AF_INET, socket.SOCK_DGRAM).sendto(resp.encode(), addr)

# SSDP would also answer real Hearth servers on the network; tests point the server at the
# description URLs directly (upnp_devices) instead. Set FAKE_SSDP=1 to answer discovery anyway.
import os
if os.environ.get("FAKE_SSDP") == "1":
    threading.Thread(target=ssdp, daemon=True).start()
while True: time.sleep(1)
