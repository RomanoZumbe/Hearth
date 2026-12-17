"""Fake TIDAL (JSON:API), Spotify Web API, Radio Browser and an ICY radio stream, for testing Hearth."""
import json, sys, threading, time, urllib.parse
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

MP3 = open(sys.argv[1], "rb").read()
LOG = sys.argv[2]
PORT = 18600
calls = []

def log(path, auth, method="GET", body=None):
    calls.append({"path": path, "auth": auth, "method": method, "body": body})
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

# ---- Spotify accounts (PKCE): codes handed out by /authorize, the tokens that are valid now.
# Refresh tokens rotate on every refresh: only the latest one is accepted, so Hearth must keep
# the new one. POST /spotify/control {"expire": true} invalidates the access tokens given out so
# far (the next API call gets 401); {"revoke": true} also the refresh token (invalid_grant).
SP = {"codes": {}, "access": set(), "refresh": None, "n": 0, "grants": []}

def b64url_sha256(s):
    import base64, hashlib
    return base64.urlsafe_b64encode(hashlib.sha256(s.encode()).digest()).decode().rstrip("=")

S_ALBUM = {"id": "abc", "name": "Origin of Symmetry", "album_type": "album", "release_date": "2001-06-18", "total_tracks": 2,
           "artists": [{"id": "m", "name": "Muse"}], "images": [{"url": "https://i.example/oos-640", "width": 640}]}
S_TRACKS = [{"id": "t1", "uri": "spotify:track:t1", "type": "track", "name": "New Born", "track_number": 1, "disc_number": 1, "duration_ms": 363000, "artists": [{"id": "m", "name": "Muse"}]},
            {"id": "t2", "uri": "spotify:track:t2", "type": "track", "name": "Bliss", "track_number": 2, "disc_number": 1, "duration_ms": 252000, "artists": [{"id": "m", "name": "Muse"}]}]

S_PLAYLIST = {"id": "p1", "name": "Road Trip", "owner": {"display_name": "Test Listener"}, "items": {"total": 2},
              "images": [{"url": "https://i.example/road", "width": 300}]}

# The account's library (Spotify library plan): served two to a page, so paging is exercised.
# A followed "Test Band" is also an artist of the test music (one entry with both sources).
S_SAVED = [
    {"added_at": "2026-12-01T10:00:00Z", "album": S_ALBUM},
    {"added_at": "2026-11-20T10:00:00Z", "album": {"id": "okc", "name": "OK Computer", "album_type": "album", "release_date": "1997-05-21", "total_tracks": 12,
                                                    "artists": [{"id": "rh", "name": "Radiohead"}], "images": [{"url": "https://i.example/okc", "width": 640}]}},
    {"added_at": "2026-12-10T10:00:00Z", "album": {"id": "tbl", "name": "Live in Spotify", "album_type": "album", "release_date": "2024", "total_tracks": 9,
                                                    "artists": [{"id": "tb", "name": "Test Band"}], "images": []}},
]
S_FOLLOWED = [{"id": "m", "name": "Muse", "images": []}, {"id": "rh", "name": "Radiohead", "images": [{"url": "https://i.example/rh", "width": 300}]},
              {"id": "tb", "name": "Test Band", "images": []}]
S_PLAYLISTS = [S_PLAYLIST, {"id": "p2", "name": "Chill", "owner": {"display_name": "Spotify Friend"}, "items": {"total": 40}, "images": []},
               {"id": "p3", "name": "Morning", "owner": {"display_name": "Test Listener"}, "tracks": {"total": 7}, "images": []}]
# Short tracks for Hearth's queue (Spotify library plan, phases 3–4): the fake player page plays
# each for its length (4 s) and reports the end like the SDK.
S_SHORT_ALBUM = {"id": "shorts", "name": "Short Pieces", "album_type": "album", "release_date": "2025", "total_tracks": 3,
                 "artists": [{"id": "sp", "name": "Short Player"}], "images": [{"url": "https://i.example/shorts", "width": 640}]}
S_SHORTS = [{"id": f"s{i}", "uri": f"spotify:track:s{i}", "type": "track", "name": f"Short {n}", "track_number": i, "disc_number": 1, "duration_ms": 4000,
             "artists": [{"id": "sp", "name": "Short Player"}]} for i, n in ((1, "One"), (2, "Two"), (3, "Three"))]
S_CATALOG = {t["uri"]: dict(t, album=S_SHORT_ALBUM) for t in S_SHORTS}
for t in S_TRACKS:
    S_CATALOG[f"spotify:track:{t['id']}"] = dict(t, uri=f"spotify:track:{t['id']}", type="track", album=S_ALBUM)
# Liked Songs: two of the short ones (newest first)
S_LIKED = [{"added_at": "2026-12-12T10:00:00Z", "track": S_CATALOG["spotify:track:s2"]}, {"added_at": "2026-12-01T10:00:00Z", "track": S_CATALOG["spotify:track:s3"]}]
# What Hearth asked each device to play: device id → {seq, uris, position_ms, queue}; the fake
# player page polls GET /spotify/control/player?device=<id>
PLAYER = {}
# Devices Spotify has forgotten (it drops an idle Web Playback SDK device without the page
# noticing): POST /spotify/control {"forget": id} adds one, {"register": id} (the fake page,
# when Hearth has it connect again) takes it out. Player calls aimed at one get 404.
FORGOTTEN = set()

def device_of(path, body):
    q = urllib.parse.parse_qs(urllib.parse.urlparse(path).query)
    ids = (body or {}).get("device_ids") if isinstance(body, dict) else None
    return q.get("device_id", [""])[0] or (ids[0] if ids else "")

# POST /spotify/control {"library": {"albums": n}} keeps only the first n saved albums (a sync then drops the rest)
LIB = {"albums": len(S_SAVED), "dup": False}
# {"library": {"dup": true}} also saves "First Light (Remastered 2024)" by Test Band: the same
# album as one in the test music (Hearth shows it once, your own copy first)
S_DUP = {"added_at": "2026-12-14T10:00:00Z", "album": {"id": "flr", "name": "First Light (Remastered 2024)", "album_type": "album", "release_date": "2024", "total_tracks": 3,
                                                     "artists": [{"id": "tb", "name": "Test Band"}], "images": [{"url": "https://i.example/flr", "width": 640}]}}

def page(items, q, base):
    """Offset paging two at a time, with an absolute `next` like Spotify's."""
    off = int(q.get("offset", ["0"])[0])
    nxt = f"{base}?offset={off + 2}&limit=2" if off + 2 < len(items) else None
    return {"items": items[off:off + 2], "next": nxt, "total": len(items)}

class H(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    def log_message(self, *a): pass

    def send_json(self, obj, code=200, ctype="application/json"):
        b = json.dumps(obj).encode()
        self.send_response(code); self.send_header("content-type", ctype); self.send_header("content-length", str(len(b))); self.end_headers(); self.wfile.write(b)

    def do_POST(self):
        n = int(self.headers.get("content-length", 0)); body = self.rfile.read(n).decode()
        log(self.path, self.headers.get("authorization", ""))
        if self.path.startswith("/spotify/v1/me/player/queue"):
            log(self.path, self.headers.get("authorization", ""), "POST", None)
            q = urllib.parse.parse_qs(urllib.parse.urlparse(self.path).query)
            dev, uri = q.get("device_id", [""])[0], q.get("uri", [""])[0]
            if dev in FORGOTTEN:
                return self.send_json({"error": {"status": 404, "message": "Device not found", "reason": "NO_ACTIVE_DEVICE"}}, 404)
            if dev in PLAYER:
                PLAYER[dev]["queue"].append(S_CATALOG.get(uri, {"uri": uri, "name": uri, "duration_ms": 4000}))
            self.send_response(204); self.send_header("content-length", "0"); self.end_headers(); return
        if self.path == "/spotify/control":
            c = json.loads(body or "{}")
            if c.get("expire") or c.get("revoke"):
                SP["access"].clear()
            if c.get("revoke"):
                SP["refresh"] = None
            if "library" in c:
                LIB.update(c["library"])
            if c.get("forget"):
                FORGOTTEN.add(c["forget"])
            if c.get("register"):
                FORGOTTEN.discard(c["register"])
            return self.send_json({"grants": SP["grants"]})
        if self.path == "/spotify/accounts/api/token":
            f = {k: v[0] for k, v in urllib.parse.parse_qs(body).items()}
            SP["grants"].append(f.get("grant_type"))
            if self.headers.get("authorization"):
                return self.send_json({"error": "invalid_request", "error_description": "no client secret with PKCE"}, 400)
            if f.get("grant_type") == "authorization_code":
                c = SP["codes"].pop(f.get("code", ""), None)
                if not c:
                    return self.send_json({"error": "invalid_grant", "error_description": "Invalid authorization code"}, 400)
                if c["redirect_uri"] != f.get("redirect_uri") or c["client_id"] != f.get("client_id"):
                    return self.send_json({"error": "invalid_grant", "error_description": "Invalid redirect URI"}, 400)
                if b64url_sha256(f.get("code_verifier", "")) != c["challenge"]:
                    return self.send_json({"error": "invalid_grant", "error_description": "code_verifier was incorrect"}, 400)
            elif f.get("grant_type") == "refresh_token":
                if not SP["refresh"] or f.get("refresh_token") != SP["refresh"] or f.get("client_id") != "testclient":
                    return self.send_json({"error": "invalid_grant", "error_description": "Refresh token revoked"}, 400)
            else:
                return self.send_json({"error": "unsupported_grant_type"}, 400)
            SP["n"] += 1
            tok, ref = f"UTOKEN-{SP['n']}", f"REFRESH-{SP['n']}"
            SP["access"].add(tok); SP["refresh"] = ref
            return self.send_json({"access_token": tok, "token_type": "Bearer", "expires_in": 3600, "refresh_token": ref,
                                   "scope": "streaming user-read-email user-read-private user-read-playback-state user-modify-playback-state"})
        if self.path in ("/tidal/token", "/spotify/token"):
            if "grant_type=client_credentials" not in body or not self.headers.get("authorization", "").startswith("Basic "):
                return self.send_json({"error": "invalid_request"}, 400)
            if self.headers["authorization"] == "Basic YmFkOmJhZA==":  # bad:bad
                return self.send_json({"error": "invalid_client", "error_description": "Invalid client"}, 401)
            return self.send_json({"access_token": "TOKEN", "token_type": "Bearer", "expires_in": 3600})
        self.send_json({}, 404)

    def do_PUT(self):
        """The Web API's player: play on a device, transfer, shuffle, repeat (logged with body)."""
        n = int(self.headers.get("content-length", 0)); body = self.rfile.read(n).decode()
        auth = self.headers.get("authorization", "")
        log(self.path, auth, "PUT", json.loads(body) if body.strip() else None)
        u = urllib.parse.urlparse(self.path); p = u.path
        if p.startswith("/spotify/v1/"):
            if auth.removeprefix("Bearer ") not in SP["access"]:
                return self.send_json({"error": {"status": 401, "message": "The access token expired"}}, 401)
            if p.startswith("/spotify/v1/me/player") and device_of(self.path, json.loads(body) if body.strip() else None) in FORGOTTEN:
                return self.send_json({"error": {"status": 404, "message": "Device not found", "reason": "NO_ACTIVE_DEVICE"}}, 404)
            if p == "/spotify/v1/me/player/play":
                b = json.loads(body) if body.strip() else {}
                dev = urllib.parse.parse_qs(u.query).get("device_id", [""])[0]
                if b.get("uris"):
                    prev = PLAYER.get(dev, {}).get("seq", 0)
                    PLAYER[dev] = {"seq": prev + 1, "tracks": [S_CATALOG.get(x, {"uri": x, "name": x, "duration_ms": 4000}) for x in b["uris"]], "position_ms": b.get("position_ms", 0), "queue": []}
            if p in ("/spotify/v1/me/player/play", "/spotify/v1/me/player", "/spotify/v1/me/player/shuffle", "/spotify/v1/me/player/repeat"):
                self.send_response(204); self.send_header("content-length", "0"); self.end_headers(); return
            # saving and following: the library path of 2026 works, the old ones are refused
            if p == "/spotify/v1/me/library":
                self.send_response(200); self.send_header("content-length", "0"); self.end_headers(); return
            if p in ("/spotify/v1/me/albums", "/spotify/v1/me/following"):
                return self.send_json({"error": {"status": 403, "message": "Forbidden"}}, 403)
        self.send_json({"error": {"status": 404, "message": "Not found"}}, 404)

    def do_GET(self):
        u = urllib.parse.urlparse(self.path); q = urllib.parse.parse_qs(u.query); p = u.path
        auth = self.headers.get("authorization", "")
        if not p.startswith("/spotify/control"):
            log(self.path, auth)
        if p == "/spotify/control/player":  # the fake player page asks what to play
            dev = q.get("device", [""])[0]
            st = PLAYER.get(dev)
            if st and st["queue"] and q.get("take") == ["1"]:
                nxt = st["queue"].pop(0)
                return self.send_json({"next": nxt})
            return self.send_json(st or {})
        if p == "/stream.mp3":
            return self.stream()
        if p == "/spotify/accounts/authorize":
            g = {k: v[0] for k, v in q.items()}
            back = g.get("redirect_uri", "")
            if g.get("client_id") == "declines":
                to = f"{back}?error=access_denied&state={urllib.parse.quote(g.get('state', ''))}"
            elif g.get("response_type") != "code" or g.get("code_challenge_method") != "S256" or "streaming" not in g.get("scope", ""):
                return self.send_json({"error": "bad authorize request"}, 400)
            else:
                code = f"CODE-{len(SP['codes']) + SP['n'] + 1}"
                SP["codes"][code] = {"challenge": g.get("code_challenge"), "redirect_uri": back, "client_id": g.get("client_id")}
                to = f"{back}?code={code}&state={urllib.parse.quote(g.get('state', ''))}"
            self.send_response(302); self.send_header("location", to); self.send_header("content-length", "0"); self.end_headers()
            return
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
            if auth.removeprefix("Bearer ") not in SP["access"]:
                return self.send_json({"error": {"status": 401, "message": "The access token expired"}}, 401)
            path = p[len("/spotify/v1"):]
            if path == "/me":
                return self.send_json({"id": "testuser", "display_name": "Test Listener", "product": "premium", "country": "DE"})
            if path in ("/search", "/albums/abc") and q.get("market") != ["from_token"]:
                return self.send_json({"error": {"status": 400, "message": "market should be from_token"}}, 400)
            if path == "/search":
                return self.send_json({"albums": {"items": [S_ALBUM]}, "artists": {"items": [{"id": "m", "name": "Muse", "images": [{"url": "https://i.example/muse", "width": 640}]}]},
                                       "tracks": {"items": [dict(S_TRACKS[0], album=S_ALBUM)]}})
            if path == "/albums/abc":
                return self.send_json(dict(S_ALBUM, tracks={"items": S_TRACKS, "next": None}))
            if path == "/artists/m":
                return self.send_json({"id": "m", "name": "Muse", "images": [{"url": "https://i.example/muse", "width": 640}]})
            if path == "/artists/m/albums":
                return self.send_json({"items": [S_ALBUM], "next": None})
            # the account's library (Spotify Connect plan, phase 5)
            base = f"http://{self.headers.get('host')}/spotify/v1"
            if path == "/albums/flr":
                return self.send_json(dict(S_DUP["album"], tracks={"items": [dict(t, id=f"fl{i}", uri=f"spotify:track:fl{i}", name=f"Tone {i}") for i, t in enumerate(S_SHORTS, 1)], "next": None}))
            if path == "/albums/shorts":
                return self.send_json(dict(S_SHORT_ALBUM, tracks={"items": S_SHORTS, "next": None}))
            if path == "/albums/shorts/tracks":
                return self.send_json({"items": S_SHORTS, "next": None})
            if path.startswith("/tracks/"):
                t = S_CATALOG.get(f"spotify:track:{path[8:]}")
                return self.send_json(t) if t else self.send_json({"error": {"status": 404, "message": "Not found"}}, 404)
            if path == "/me/playlists":
                return self.send_json(page(S_PLAYLISTS, q, f"{base}/me/playlists"))
            if path == "/playlists/p1":
                return self.send_json(S_PLAYLIST)
            if path == "/playlists/p1/tracks":  # refused to developer apps since 2026, like Spotify
                return self.send_json({"error": {"status": 403, "message": "Forbidden"}}, 403)
            if path == "/me/albums":
                return self.send_json(page(S_SAVED[:LIB["albums"]] + ([S_DUP] if LIB["dup"] else []), q, f"{base}/me/albums"))
            # what Settings → Spotify → Check access tries (Spotify library plan, phase 0); Liked
            # Songs answer 403 like an endpoint a developer app may not use
            if path == "/me/following":  # cursor paging
                after = q.get("after", [None])[0]
                i = 0 if after is None else next(n for n, a in enumerate(S_FOLLOWED) if a["id"] == after) + 1
                chunk = S_FOLLOWED[i:i + 2]
                nxt = f"{base}/me/following?type=artist&limit=2&after={chunk[-1]['id']}" if i + 2 < len(S_FOLLOWED) else None
                return self.send_json({"artists": {"items": chunk, "next": nxt, "cursors": {"after": chunk[-1]["id"] if nxt else None}}})
            if path == "/me/tracks":
                return self.send_json(page(S_LIKED, q, f"{base}/me/tracks"))
            if path in ("/me/player", "/me/player/queue"):
                self.send_response(204); self.end_headers(); return
            if path == "/me/albums/contains":
                return self.send_json({"error": {"status": 403, "message": "Forbidden"}}, 403)  # refused since 2026, like Spotify
            if path == "/albums/abc/tracks":
                return self.send_json({"items": S_TRACKS, "next": None})
            if path == "/playlists/p1/items":
                return self.send_json({"items": [{"item": dict(t, album=S_ALBUM, type="track", uri=f"spotify:track:{t['id']}")} for t in S_TRACKS] + [{"item": None}, {"item": {"id": "ep1", "type": "episode", "name": "A podcast"}}], "next": None})
            if path == "/me/library/contains":
                return self.send_json([True])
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
