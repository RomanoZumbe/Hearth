"""A fake MusicBrainz web service (just what Hearth's genre lookup uses). argv: port, log file.
Albums: "Quiet" has release-group genres, "Obscure" only artist genres, anything else isn't found."""
import json, re, sys, urllib.parse
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

PORT, LOG = int(sys.argv[1]), sys.argv[2]
GROUPS = {
    "quiet": {"genres": [{"name": "dream pop", "count": 8}, {"name": "shoegaze", "count": 5}, {"name": "noise", "count": 1}], "artist": "a-tagger"},
    "obscure": {"genres": [], "artist": "a-tagger"},
}
ARTISTS = {"a-tagger": [{"name": "post-rock", "count": 3}]}


class H(BaseHTTPRequestHandler):
    def do_GET(self):
        u = urllib.parse.urlparse(self.path)
        q = urllib.parse.parse_qs(u.query)
        with open(LOG, "a") as f:
            f.write(json.dumps({"path": u.path, "query": q.get("query", [""])[0], "ua": self.headers.get("User-Agent")}) + "\n")
        body = {}
        if u.path.rstrip("/") == "/release-group":
            m = re.search(r'releasegroup:"([^"]*)"', q.get("query", [""])[0])
            a = re.search(r'artist:"([^"]*)"', q.get("query", [""])[0])
            title = m.group(1) if m else ""
            hit = GROUPS.get(title.lower())
            body = {"release-groups": [{"id": "rg-" + title.lower(), "score": 100, "title": title,
                                        "artist-credit": [{"name": a.group(1) if a else "", "artist": {"id": hit["artist"]}}]}] if hit else []}
        elif u.path.startswith("/release-group/"):
            key = u.path.rsplit("/", 1)[1].removeprefix("rg-")
            g = GROUPS[key]
            body = {"id": "rg-" + key, "genres": g["genres"], "artist-credit": [{"name": "Tagger", "artist": {"id": g["artist"]}}]}
        elif u.path.startswith("/artist/"):
            body = {"genres": ARTISTS.get(u.path.rsplit("/", 1)[1], [])}
        b = json.dumps(body).encode()
        self.send_response(200); self.send_header("content-type", "application/json"); self.end_headers(); self.wfile.write(b)

    def log_message(self, *a):
        pass


ThreadingHTTPServer(("127.0.0.1", PORT), H).serve_forever()
