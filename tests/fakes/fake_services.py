"""Fake TIDAL (JSON:API), Spotify Web API, Radio Browser and an ICY radio stream, for testing Hearth."""
import json, sys, threading, time, urllib.parse
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

MP3 = open(sys.argv[1], "rb").read()
LOG = sys.argv[2]
PORT = 18600
calls = []

def log(path, auth):
    calls.append({"path": path, "auth": auth})
    json.dump(calls, open(LOG, "w"))

def art(id_, base):
    return {"id": id_, "type": "artworks", "attributes": {"files": [
        {"href": f"https://img.example/{base}-160.jpg", "meta": {"width": 160, "height": 160}},
        {"href": f"https://img.example/{base}-640.jpg", "meta": {"width": 640, "height": 640}}]}}

T_ARTIST = {"id": "7", "type": "artists", "attributes": {"name": "Santana"}, "relationships": {"profileArt": {"data": [{"id": "pa7", "type": "artworks"}]}}}
T_ALBUM = {"id": "100", "type": "albums", "attributes": {"title": "Abraxas", "releaseDate": "1970-09-23", "numberOfItems": 2, "duration": "PT9M", "albumType": "ALBUM"},
           "relationships": {"artists": {"data": [{"id": "7", "type": "artists"}]}, "coverArt": {"data": [{"id": "ca100", "type": "artworks"}]},
                             "items": {"data": [{"id": "1001", "type": "tracks", "meta": {"trackNumber": 1, "volumeNumber": 1}},
                                                {"id": "1002", "type": "tracks", "meta": {"trackNumber": 2, "volumeNumber": 1}}]}}}
T_TRACKS = [{"id": "1001", "type": "tracks", "attributes": {"title": "Singing Winds, Crying Beasts", "duration": "PT4M48S"},
             "relationships": {"albums": {"data": [{"id": "100", "type": "albums"}]}, "artists": {"data": [{"id": "7", "type": "artists"}]}}},
            {"id": "1002", "type": "tracks", "attributes": {"title": "Black Magic Woman", "duration": "PT5M24S"},
             "relationships": {"albums": {"data": [{"id": "100", "type": "albums"}]}, "artists": {"data": [{"id": "7", "type": "artists"}]}}}]

S_ALBUM = {"id": "abc", "name": "Origin of Symmetry", "album_type": "album", "release_date": "2001-06-18", "total_tracks": 2,
           "artists": [{"id": "m", "name": "Muse"}], "images": [{"url": "https://i.example/oos-640", "width": 640}]}
S_TRACKS = [{"id": "t1", "name": "New Born", "track_number": 1, "disc_number": 1, "duration_ms": 363000, "artists": [{"id": "m", "name": "Muse"}]},
            {"id": "t2", "name": "Bliss", "track_number": 2, "disc_number": 1, "duration_ms": 252000, "artists": [{"id": "m", "name": "Muse"}]}]

class H(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    def log_message(self, *a): pass

    def send_json(self, obj, code=200, ctype="application/json"):
        b = json.dumps(obj).encode()
        self.send_response(code); self.send_header("content-type", ctype); self.send_header("content-length", str(len(b))); self.end_headers(); self.wfile.write(b)

    def do_POST(self):
        n = int(self.headers.get("content-length", 0)); body = self.rfile.read(n).decode()
        log(self.path, self.headers.get("authorization", ""))
        if self.path in ("/tidal/token", "/spotify/token"):
            if "grant_type=client_credentials" not in body or not self.headers.get("authorization", "").startswith("Basic "):
                return self.send_json({"error": "invalid_request"}, 400)
            if self.headers["authorization"] == "Basic YmFkOmJhZA==":  # bad:bad
                return self.send_json({"error": "invalid_client", "error_description": "Invalid client"}, 401)
            return self.send_json({"access_token": "TOKEN", "token_type": "Bearer", "expires_in": 3600})
        self.send_json({}, 404)

    def do_GET(self):
        u = urllib.parse.urlparse(self.path); q = urllib.parse.parse_qs(u.query); p = u.path
        auth = self.headers.get("authorization", "")
        log(self.path, auth)
        if p == "/stream.mp3":
            return self.stream()
        if p.startswith("/radio/"):
            st = {"stationuuid": "st-1", "name": "Hearth Test FM", "url": f"http://127.0.0.1:{PORT}/stream.mp3", "url_resolved": f"http://127.0.0.1:{PORT}/stream.mp3",
                  "favicon": "https://img.example/fm.png", "countrycode": "DE", "codec": "MP3", "bitrate": 128, "tags": "test"}
            hls = dict(st, stationuuid="st-hls", name="HLS Only", url_resolved="http://x/live.m3u8")
            return self.send_json([st, hls])
        if p.startswith("/tidal/v2/"):
            if auth != "Bearer TOKEN" or "countryCode" not in q:
                return self.send_json({"errors": [{"detail": "bad auth or missing countryCode"}]}, 401 if auth != "Bearer TOKEN" else 400, "application/vnd.api+json")
            path = p[len("/tidal/v2"):]
            J = lambda o: self.send_json(o, 200, "application/vnd.api+json")
            if path == "/searchResults":
                return J({"data": {"id": q["filter[query]"][0], "type": "searchResults", "relationships": {
                    "albums": {"data": [{"id": "100", "type": "albums"}]}, "artists": {"data": [{"id": "7", "type": "artists"}]},
                    "tracks": {"data": [{"id": "1002", "type": "tracks"}]}}}})
            if path == "/tracks":
                return J({"data": [t for t in T_TRACKS if t["id"] in q.get("filter[id]", [])], "included": [T_ALBUM, T_ARTIST]})
            if path == "/albums":
                return J({"data": [T_ALBUM] if "100" in q.get("filter[id]", []) else [], "included": [T_ARTIST, art("ca100", "abraxas")]})
            if path == "/artists":
                return J({"data": [T_ARTIST] if "7" in q.get("filter[id]", []) else [], "included": [art("pa7", "santana")]})
            if path == "/albums/100":
                return J({"data": T_ALBUM, "included": [T_ARTIST, art("ca100", "abraxas")] + T_TRACKS})
            if path == "/artists/7":
                a = dict(T_ARTIST); a["relationships"] = dict(a["relationships"], albums={"data": [{"id": "100", "type": "albums"}]})
                return J({"data": a, "included": [T_ALBUM, art("pa7", "santana")]})
            return J({"errors": [{"detail": "not found"}]})
        if p.startswith("/spotify/v1/"):
            if auth != "Bearer TOKEN":
                return self.send_json({"error": {"status": 401, "message": "Invalid access token"}}, 401)
            path = p[len("/spotify/v1"):]
            if path == "/search":
                return self.send_json({"albums": {"items": [S_ALBUM]}, "artists": {"items": [{"id": "m", "name": "Muse", "images": [{"url": "https://i.example/muse", "width": 640}]}]},
                                       "tracks": {"items": [dict(S_TRACKS[0], album=S_ALBUM)]}})
            if path == "/albums/abc":
                return self.send_json(dict(S_ALBUM, tracks={"items": S_TRACKS, "next": None}))
            if path == "/artists/m":
                return self.send_json({"id": "m", "name": "Muse", "images": [{"url": "https://i.example/muse", "width": 640}]})
            if path == "/artists/m/albums":
                return self.send_json({"items": [S_ALBUM], "next": None})
            return self.send_json({"error": {"status": 404, "message": "Not found"}}, 404)
        self.send_json({}, 404)

    def stream(self):
        """Endless MP3 at ~real time with ICY metadata every 8192 bytes; title changes every ~3 s."""
        metaint = 8192
        self.send_response(200)
        self.send_header("content-type", "audio/mpeg")
        if self.headers.get("icy-metadata") == "1":
            self.send_header("icy-metaint", str(metaint))
        self.send_header("connection", "close")
        self.end_headers()
        pos, sent, t0, n = 0, 0, time.time(), 0
        try:
            while True:
                chunk = MP3[pos:pos + metaint]
                if len(chunk) < metaint:
                    chunk += MP3[:metaint - len(chunk)]
                pos = (pos + metaint) % len(MP3)
                self.wfile.write(chunk)
                sent += len(chunk)
                if self.headers.get("icy-metadata") == "1":
                    title = f"Test Artist - Song {1 + int((time.time() - t0) // 3)}"
                    meta = f"StreamTitle='{title}';".encode()
                    pad = (16 - len(meta) % 16) % 16
                    meta += b"\0" * pad
                    self.wfile.write(bytes([len(meta) // 16]) + meta)
                # pace at 128 kbps (16 KB/s) after a 64 KB burst
                ahead = (sent - 65536) / 16000 - (time.time() - t0)
                if ahead > 0:
                    time.sleep(ahead)
        except (BrokenPipeError, ConnectionResetError):
            pass

ThreadingHTTPServer(("127.0.0.1", PORT), H).serve_forever()
