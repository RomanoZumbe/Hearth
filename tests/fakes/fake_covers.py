"""Fake cover sources for the cover search: MusicBrainz (release-group search), the Cover Art
Archive, iTunes, Deezer and Discogs, all on one port, plus the pictures they point to.
argv: port, log file (one JSON line per request: path, query, user agent, authorization).

- Every source returns two results for any search; the pictures are small PNGs of a colour
  per name, served at /img/<name>.png.
- An artist named "fail" makes Deezer answer HTTP 500.
- An album named "Gif" makes iTunes' full-size picture a GIF; "Huge" makes it 11 MB.
- Discogs wants the header "Authorization: Discogs token=good-token", else 401."""
import json, os, struct, sys, urllib.parse, zlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

PORT, LOG = int(sys.argv[1]), sys.argv[2]
B = f"http://127.0.0.1:{PORT}"


def png(name, size=8):
    h = zlib.crc32(name.encode())
    rgb = bytes([h & 255, (h >> 8) & 255, (h >> 16) & 255])

    def chunk(t, d):
        return struct.pack(">I", len(d)) + t + d + struct.pack(">I", zlib.crc32(t + d) & 0xFFFFFFFF)
    raw = b"".join(b"\x00" + rgb * size for _ in range(size))
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", size, size, 8, 2, 0, 0, 0)) + chunk(b"IDAT", zlib.compress(raw)) + chunk(b"IEND", b"")


class H(BaseHTTPRequestHandler):
    def send(self, code, body, ctype="application/json"):
        b = body if isinstance(body, bytes) else json.dumps(body).encode()
        self.send_response(code); self.send_header("content-type", ctype); self.send_header("content-length", str(len(b))); self.end_headers(); self.wfile.write(b)

    def do_GET(self):
        u = urllib.parse.urlparse(self.path)
        q = {k: v[0] for k, v in urllib.parse.parse_qs(u.query).items()}
        with open(LOG, "a") as f:
            f.write(json.dumps({"path": u.path, "query": q, "ua": self.headers.get("User-Agent"), "auth": self.headers.get("Authorization")}) + "\n")
        p = u.path
        if p.startswith("/img/"):
            name = p[5:]
            if name.endswith(".gif"):
                return self.send(200, b"GIF89a" + b"\x00" * 64, "image/gif")
            if name.startswith("huge"):
                return self.send(200, b"\xff\xd8\xff\xe0" + b"\x00" * (11 << 20), "image/jpeg")
            return self.send(200, png(name), "image/png")
        # disc IDs (HEARTH_FAKE_DISCID_DIR/<id>.json) and AccurateRip files (HEARTH_FAKE_AR_DIR)
        if p.startswith("/mb/discid/"):
            f = os.path.join(os.environ.get("HEARTH_FAKE_DISCID_DIR", "/nonexistent"), p.rsplit("/", 1)[1] + ".json")
            return self.send(200, json.load(open(f))) if os.path.exists(f) else self.send(404, {"error": "Not Found"})
        if p.startswith("/ar/accuraterip/"):
            f = os.path.join(os.environ.get("HEARTH_FAKE_AR_DIR", "/nonexistent"), p.rsplit("/", 1)[1])
            return self.send(200, open(f, "rb").read(), "application/octet-stream") if os.path.exists(f) else self.send(404, b"", "text/plain")
        # release groups with genres and a first release date (year and genre of drafts)
        if p == "/mb/release-group/rg-tones":
            return self.send(200, {"id": "rg-tones", "title": "Tones LP", "first-release-date": "2020-03-01", "artist-credit": [{"name": "Tone Band", "joinphrase": "", "artist": {"id": "ar-tone"}}],
                                   "genres": [{"name": "ambient", "count": 5}, {"name": "drone", "count": 2}, {"name": "noise", "count": 1}]})
        if p == "/mb/release-group/rg-p":
            return self.send(200, {"id": "rg-p", "title": "Album P", "first-release-date": "2011-06-01", "artist-credit": [{"name": "Band", "joinphrase": "", "artist": {"id": "ar-band"}}], "genres": [{"name": "shoegaze", "count": 3}]})
        if p == "/mb/release-group/" and "Album P" in q.get("query", ""):
            return self.send(200, {"release-groups": [{"id": "rg-p", "score": 100, "title": "Album P", "first-release-date": "2011-06-01", "artist-credit": [{"name": "Band", "joinphrase": ""}]}]})
        if p == "/mb/release-group/":
            return self.send(200, {"release-groups": [{"id": f"rg{i}", "score": 100 - i, "title": f"CAA Album {i}", "first-release-date": "1999-01-01",
                                                       "artist-credit": [{"name": "CAA Artist", "joinphrase": ""}]} for i in (1, 2)]})
        if p == "/mb/release/":
            return self.send(200, {"releases": [
                {"id": "rel-1", "title": "First Light (Deluxe)", "date": "2021-03-01", "country": "DE", "track-count": 3,
                 "artist-credit": [{"name": "Test Band", "joinphrase": ""}], "media": [{"format": "CD", "track-count": 3}]},
                {"id": "rel-2", "title": "First Light", "date": "2020", "country": "XW", "track-count": 4,
                 "artist-credit": [{"name": "Test Band", "joinphrase": ""}], "media": [{"format": "Digital Media", "track-count": 4}]}]})
        if p == "/mb/release/rel-tones":
            tr = lambda n, t: {"position": n, "number": str(n), "title": t, "length": 6000, "recording": {"id": f"rec-{n}"}}
            return self.send(200, {"id": "rel-tones", "title": "Tones LP", "date": "2020", "artist-credit": [{"name": "Tone Band", "joinphrase": ""}], "release-group": {"id": "rg-tones"},
                                   "media": [{"position": 1, "format": "CD", "tracks": [tr(1, "Song One"), tr(2, "Song Two"), tr(3, "Song Three")]}]})
        if p == "/mb/release/rel-1":
            tr = lambda n, t, a=None: {"position": n, "number": str(n), "title": t, "length": 4000,
                                       **({"artist-credit": [{"name": a, "joinphrase": ""}]} if a else {})}
            return self.send(200, {"id": "rel-1", "title": "First Light (Deluxe)", "date": "2021-03-01",
                                   "artist-credit": [{"name": "Test Band", "joinphrase": ""}],
                                   "media": [{"position": 1, "format": "CD", "tracks": [tr(1, "Sunrise"), tr(2, "Midday", "Test Band feat. Guest"), tr(3, "Sunset")]}]})
        if p.startswith("/caa/release-group/") or p.startswith("/caa/release/"):
            _, _, _, rg, size = p.split("/")
            return self.send(200, png(f"caa-{rg}-{size}"), "image/png")
        if p == "/itunes/search":
            term = q.get("term", "")
            def art(i):
                if "Gif" in term:
                    return f"{B}/img/itunes{i}-100x100bb.gif"
                if "Huge" in term:
                    return f"{B}/img/huge{i}-100x100bb.jpg"
                return f"{B}/img/itunes{i}-100x100bb.png"
            return self.send(200, {"results": [{"collectionName": f"iTunes Album {i}", "artistName": "iTunes Artist", "releaseDate": "2001-05-05T00:00:00Z",
                                                "artworkUrl100": art(i)} for i in (1, 2)]})
        if p == "/deezer/search/album":
            if 'artist:"fail"' in q.get("q", ""):
                return self.send(500, {"error": "broken"})
            return self.send(200, {"data": [{"title": f"Deezer Album {i}", "artist": {"name": "Deezer Artist"}, "cover_medium": f"{B}/img/deezer{i}-m.png",
                                             "cover_xl": f"{B}/img/deezer{i}-xl.png"} for i in (1, 2)]})
        if p == "/discogs/database/search":
            if self.headers.get("Authorization") != "Discogs token=good-token":
                return self.send(401, {"message": "You must authenticate"})
            return self.send(200, {"results": [{"title": f"Discogs Artist - Discogs Album {i}", "year": "1987", "thumb": f"{B}/img/discogs{i}-t.png",
                                                "cover_image": f"{B}/img/discogs{i}-full.png"} for i in (1, 2, 2)]})  # the duplicate is dropped
        self.send(404, {})

    def do_POST(self):
        u = urllib.parse.urlparse(self.path)
        body = self.rfile.read(int(self.headers.get("content-length") or 0)).decode()
        form = {k: v[0] for k, v in urllib.parse.parse_qs(body).items()}
        with open(LOG, "a") as f:
            f.write(json.dumps({"path": u.path, "form": form, "ua": self.headers.get("User-Agent")}) + "\n")
        if u.path != "/acoustid/v2/lookup":
            return self.send(404, {})
        if form.get("client") != "test-key":
            return self.send(400, {"status": "error", "error": {"code": 4, "message": "invalid API key"}})
        rel = lambda rid, title, pos: [{"id": rid, "title": title, "mediums": [{"position": 1, "track_count": 3, "tracks": [{"position": pos}]}]}]
        known = {
            "fp-440": {"id": "rec-1", "title": "Song One", "artists": [{"name": "Tone Band"}], "releases": rel("rel-tones", "Tones LP", 1)},
            "fp-660": {"id": "rec-2", "title": "Song Two", "artists": [{"name": "Tone Band"}], "releases": rel("rel-tones", "Tones LP", 2)},
            "fp-880": {"id": "rec-9", "title": "Other Song", "artists": [{"name": "Someone Else"}], "releases": rel("rel-other", "Elsewhere", 5)},
        }
        r = known.get(form.get("fingerprint", ""))
        return self.send(200, {"status": "ok", "results": [{"id": "x", "score": 0.95, "recordings": [r]}] if r else []})

    def log_message(self, *a):
        pass


ThreadingHTTPServer(("127.0.0.1", PORT), H).serve_forever()
