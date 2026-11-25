"""Theme folders and their assets (bundled Neon Tokyo): listed assets, the asset route's types,
caching headers and refusals (unknown names, other files in the folder, path tricks, themes
without a folder)."""
import json, os, sys, urllib.error, urllib.request

B = os.environ.get("HEARTH_URL", "http://127.0.0.1:9350")
ok = fail = 0


def check(name, cond, info=""):
    global ok, fail
    ok, fail = (ok + 1, fail) if cond else (ok, fail + 1)
    print("PASS" if cond else "FAIL", name, "" if cond else info, flush=True)


def get(path, headers=None):
    req = urllib.request.Request(B + path, headers=headers or {})
    try:
        with urllib.request.urlopen(req, timeout=10) as r:
            return r.status, dict(r.headers), r.read()
    except urllib.error.HTTPError as e:
        return e.code, dict(e.headers), e.read()


_, _, body = get("/api/themes")
themes = {t["id"]: t for t in json.loads(body)}
neon = themes.get("neon-tokyo")
check("folder theme listed under its folder name", neon is not None and neon["name"] == "Neon Tokyo")
check("assets listed (only the valid fixed names)", neon and neon.get("assets") == ["wallpaper.webp", "font.woff2", "icons.svg"], neon and neon.get("assets"))
check("single-file themes list no assets", "assets" not in themes["dracula"])
check("variants refer to the wallpaper by name", any(v["look"].get("background", {}).get("image") == "wallpaper.webp" for v in neon["variants"]))

code, h, data = get("/api/themes/neon-tokyo/wallpaper.webp")
check("wallpaper served as WebP", code == 200 and h.get("content-type") == "image/webp" and data[:4] == b"RIFF" and data[8:12] == b"WEBP", (code, h.get("content-type")))
check("…not sniffable, revalidated by ETag", h.get("x-content-type-options") == "nosniff" and h.get("cache-control") == "no-cache" and h.get("etag", "").startswith('"'))
code, _, _ = get("/api/themes/neon-tokyo/wallpaper.webp", {"If-None-Match": h.get("etag", "")})
check("…304 when unchanged", code == 304, code)
code, h, data = get("/api/themes/neon-tokyo/font.woff2")
check("font served as woff2", code == 200 and h.get("content-type") == "font/woff2" and data[:4] == b"wOF2", (code, h.get("content-type")))

code, h, data = get("/api/themes/neon-tokyo/icons.svg")
svg = data.decode()
check("icons served sanitised as SVG", code == 200 and h.get("content-type") == "image/svg+xml" and svg.startswith('<svg xmlns="http://www.w3.org/2000/svg">') and "<!--" not in svg, (code, h.get("content-type"), svg[:80]))
check("…with the theme's symbols and colour classes", svg.count("<symbol ") == 14 and 'class="a1"' in svg and 'class="f2 soft"' in svg, svg.count("<symbol "))
code, _, data = get("/icons/lucide.svg")
check("Lucide sprite shipped with the web app", code == 200 and data.count(b"<symbol ") == 59)
code, _, data = get("/icons/LICENSE-lucide")
check("…with its licence", code == 200 and b"ISC" in data)

for path, why in [
    ("/api/themes/neon-tokyo/theme.toml", "the theme file itself"),
    ("/api/themes/neon-tokyo/LICENSE-font.txt", "other files in the folder"),
    ("/api/themes/neon-tokyo/wallpaper.png", "a fixed name the folder doesn't have"),
    ("/api/themes/neon-tokyo/..%2F..%2FCargo.toml", "encoded path traversal"),
    ("/api/themes/..%2Fsrc/main.rs", "traversal in the theme id"),
    ("/api/themes/%2e%2e/wallpaper.webp", "dot-dot theme id"),
    ("/api/themes/dracula/wallpaper.webp", "a single-file theme"),
    ("/api/themes/nope/font.woff2", "an unknown theme"),
]:
    code, _, _ = get(path)
    check(f"refused: {why}", code == 404, code)

# web files are revalidated on each load, so theme CSS updates show without a forced reload
for path in ["/", "/app.css", "/look.css"]:
    code, h, _ = get(path)
    check(f"web file {path} revalidated (no-cache)", code == 200 and h.get("cache-control") == "no-cache", (code, h.get("cache-control")))
code, h, _ = get(f"/api/albums/{json.loads(get('/api/albums')[2])[0]['id']}/art")
check("API caching untouched (cover art keeps its own max-age)", code != 200 or h.get("cache-control") == "max-age=86400", h.get("cache-control"))

print(json.dumps({"ok": ok, "fail": fail}))
