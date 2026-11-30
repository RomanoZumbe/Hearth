"""A fake GitHub releases API for the update check (release plan, phase 7). Nothing real is
asked: Hearth's `release_api` points here.

    python3 fake_releases.py PORT

- `GET /releases?per_page=…`: the releases of the current scenario, shaped like GitHub's (tag,
  name, body, draft, prerelease, html_url, published_at, assets with browser_download_url).
- `GET /download/<tag>/<file>`: a release archive `hearth-<v>-linux-<arch>.tar.gz` (holding
  `hearth-<v>-linux-<arch>/hearth-bridge`, a small script naming its version and arch, plus
  `VERSION`) or `SHA256SUMS`.
- `POST /_scenario {"releases": [{"tag", "prerelease", "draft"}], "bad_sums": [file…]}`: what
  is published; files in `bad_sums` get a wrong line in SHA256SUMS.
- `GET /_log`: every path asked for so far; `POST /_log/clear` empties it.
- `GET /_bridge/<v>/<arch>`: the bridge file inside that archive (to compare)."""
import hashlib, io, json, sys, tarfile, threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

PORT = int(sys.argv[1])
BASE = f"http://127.0.0.1:{PORT}"
ARCHS = ("aarch64", "x86_64")
state = {"releases": [], "bad_sums": []}
log = []
lock = threading.Lock()
cache = {}


def bridge(v, arch):
    return f"#!/bin/sh\necho 'fake hearth-bridge {v} {arch}'\n".encode()


def archive(v, arch):
    key = (v, arch)
    if key not in cache:
        top = f"hearth-{v}-linux-{arch}"
        buf = io.BytesIO()
        with tarfile.open(fileobj=buf, mode="w:gz", format=tarfile.GNU_FORMAT) as t:
            d = tarfile.TarInfo(top)
            d.type, d.mode = tarfile.DIRTYPE, 0o755
            t.addfile(d)
            for name, data, mode in (("VERSION", f"{v}\n".encode(), 0o644), ("hearth", b"not the server", 0o755), ("hearth-bridge", bridge(v, arch), 0o755)):
                i = tarfile.TarInfo(f"{top}/{name}")
                i.size, i.mode = len(data), mode
                t.addfile(i, io.BytesIO(data))
        cache[key] = buf.getvalue()
    return cache[key]


def files(tag):
    v = tag[1:] if tag.startswith("v") else tag
    out = {f"hearth-{v}-linux-{a}.tar.gz": archive(v, a) for a in ARCHS}
    lines = []
    for name, data in out.items():
        h = hashlib.sha256(data).hexdigest()
        if name in state["bad_sums"]:
            h = hashlib.sha256(b"something else").hexdigest()
        lines.append(f"{h}  {name}")
    out["SHA256SUMS"] = ("\n".join(lines) + "\n").encode()
    return out


def release_json(r):
    tag = r["tag"]
    return {
        "tag_name": tag, "name": r.get("name", f"Hearth {tag[1:]}"), "body": r.get("body", f"## Highlights\n- what's new in {tag}"),
        "draft": bool(r.get("draft")), "prerelease": bool(r.get("prerelease")),
        "html_url": f"https://github.com/RomanoZumbe/Hearth/releases/tag/{tag}", "published_at": "2026-11-30T12:00:00Z",
        "assets": [{"name": n, "size": len(d), "browser_download_url": f"{BASE}/download/{tag}/{n}"} for n, d in files(tag).items()],
    }


class H(BaseHTTPRequestHandler):
    def log_message(self, *a):
        pass

    def send(self, code, body, ctype="application/json"):
        if not isinstance(body, bytes):
            body = json.dumps(body).encode()
        self.send_response(code)
        self.send_header("content-type", ctype)
        self.send_header("content-length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        path = self.path
        if path == "/_log":
            with lock:
                return self.send(200, list(log))
        if path.startswith("/_bridge/"):
            _, _, v, arch = path.split("/")
            return self.send(200, bridge(v, arch), "application/octet-stream")
        with lock:
            log.append({"path": path, "agent": self.headers.get("user-agent", "")})
            releases = list(state["releases"])
        if path.startswith("/releases"):
            return self.send(200, [release_json(r) for r in releases])
        if path.startswith("/download/"):
            parts = path.split("/")
            if len(parts) == 4 and any(r["tag"] == parts[2] for r in releases):
                f = files(parts[2]).get(parts[3])
                if f is not None:
                    return self.send(200, f, "application/octet-stream")
        self.send(404, {"message": "Not Found"})

    def do_POST(self):
        n = int(self.headers.get("content-length") or 0)
        body = json.loads(self.rfile.read(n) or b"{}")
        with lock:
            if self.path == "/_scenario":
                state["releases"] = body.get("releases", [])
                state["bad_sums"] = body.get("bad_sums", [])
                return self.send(200, {"ok": True})
            if self.path == "/_log/clear":
                log.clear()
                return self.send(200, {"ok": True})
        self.send(404, {})


ThreadingHTTPServer(("127.0.0.1", PORT), H).serve_forever()
