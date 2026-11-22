"""Wave themes on the server (wave bar plan, phase 2), on a copy of the themes folder: the list
with bundled Hearth and Hearth Line (typed look, variants), saving own wave themes, import and
export, refusals (bundled ones can't change, bad values name their key, no url()/var() in
colours), a folder wave theme with its sprite (checked type), broken files skipped."""
import json, os, struct, sys, urllib.request, urllib.error, zlib

B = os.environ.get("HEARTH_URL", "http://127.0.0.1:9350")
THEMES = sys.argv[1]
WAVES = os.path.join(THEMES, "waves")
ok = fail = 0


def check(name, cond, info=""):
    global ok, fail
    ok, fail = (ok + 1, fail) if cond else (ok, fail + 1)
    print("PASS" if cond else "FAIL", name, "" if cond else info, flush=True)


def req(method, path, body=None, raw=None, ctype="application/json"):
    data = raw if raw is not None else (json.dumps(body).encode() if body is not None else None)
    r = urllib.request.Request(B + path, method=method, data=data, headers={"content-type": ctype})
    try:
        with urllib.request.urlopen(r, timeout=15) as res:
            return res.status, res.read(), dict(res.headers)
    except urllib.error.HTTPError as e:
        return e.code, e.read(), dict(e.headers)


def waves():
    return json.loads(req("GET", "/api/waves")[1])


def png():
    """A tiny valid PNG (1×1)."""
    def chunk(t, d):
        return struct.pack(">I", len(d)) + t + d + struct.pack(">I", zlib.crc32(t + d) & 0xFFFFFFFF)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", 1, 1, 8, 6, 0, 0, 0)) + chunk(b"IDAT", zlib.compress(b"\0\0\0\0\0")) + chunk(b"IEND", b"")


# ---- the list
ws = waves()
ids = [w["id"] for w in ws]
check("bundled wave themes listed, Hearth first", ids[:1] == ["hearth"] and "hearth-line" in ids, ids)
h = ws[0]
check("Hearth: typed look (mirror bars, live line, colours from the UI theme)", h["look"]["shape"]["renderer"] == "mirror-bars" and h["look"]["shape"]["live-renderer"] == "line" and h["look"]["colors"]["played"] == "accent" and h["look"]["shape"]["center-line"] == "none", h["look"])
check("…not one made in the app", h["custom"] is False and h["name"] == "Hearth")

# ---- own wave themes
st, body, _ = req("POST", "/api/waves", {"name": "My LEDs", "look": {"shape": {"renderer": "blocks", "gap": 2, "bar-width": 4}, "colors": {"played": "#ff3cac"}, "effects": {"glow": 4}}})
mine = json.loads(body) if st == 200 else {}
check("save own: a custom wave theme", st == 200 and mine.get("id") == "custom-my-leds" and mine.get("custom") is True, (st, body[:200]))
check("…listed", any(w["id"] == "custom-my-leds" and w["look"]["shape"]["renderer"] == "blocks" for w in waves()))
st, body, _ = req("POST", "/api/waves", {"id": "custom-my-leds", "name": "My LEDs", "look": {"shape": {"renderer": "dots"}}})
check("save again: overwritten", st == 200 and json.loads(body)["look"]["shape"]["renderer"] == "dots" and sum(w["id"].startswith("custom-my-leds") for w in waves()) == 1)
check("bundled can't be overwritten", req("POST", "/api/waves", {"id": "hearth", "name": "X", "look": {}})[0] == 403)
check("bundled can't be removed", req("DELETE", "/api/waves/hearth")[0] == 403)
st, body, _ = req("POST", "/api/waves", {"name": "Bad", "look": {"shape": {"renderer": "spiral"}}})
check("bad value refused, naming the key", st == 400 and b"shape.renderer" in body, (st, body))
st, body, _ = req("POST", "/api/waves", {"name": "Bad", "look": {"colors": {"played": "url(//evil/x)"}}})
check("no url() in colours", st == 400 and b"colors.played" in body, (st, body))
st, body, _ = req("POST", "/api/waves", {"name": "Bad", "look": {"colors": {"glow": "var(--accent)"}}})
check("no var() in colours", st == 400, (st, body))
st, body, _ = req("POST", "/api/waves", {"name": "Bad", "look": {"shape": {"wobble": 1}}})
check("unknown key refused", st == 400 and b"wobble" in body, (st, body))

# ---- export / import
st, text, hdrs = req("GET", "/api/waves/hearth/export")
check("export a bundled wave theme", st == 200 and b'name = "Hearth"' in text and "attachment" in hdrs.get("content-disposition", hdrs.get("Content-Disposition", "")), (st, hdrs))
st, body, _ = req("POST", "/api/waves/import", raw=text.replace(b'name = "Hearth"', b'name = "Imported"'), ctype="application/toml")
check("import: added as own", st == 200 and json.loads(body)["id"] == "custom-imported" and json.loads(body)["look"]["shape"]["renderer"] == "mirror-bars", (st, body[:200]))
st, body, _ = req("POST", "/api/waves/import", raw=b'name = "Evil"\nscript = "alert(1)"', ctype="application/toml")
check("import of a bad file refused", st == 400 and b"script" in body, (st, body))
check("export of an unknown wave theme → 404", req("GET", "/api/waves/nope/export")[0] == 404)
check("remove own", req("DELETE", "/api/waves/custom-imported")[0] == 204 and not any(w["id"] == "custom-imported" for w in waves()))

# ---- a folder wave theme with a sprite
os.makedirs(os.path.join(WAVES, "sparkly"), exist_ok=True)
with open(os.path.join(WAVES, "sparkly", "wave.toml"), "w") as f:
    f.write('name = "Sparkly"\n[shape]\nrenderer = "dots"\n[effects]\nsparks = 0.6\nparticle = "sprite"\n[variants.calm]\nname = "Calm"\neffects = { sparks = 0.1 }\n')
with open(os.path.join(WAVES, "sparkly", "sprite.png"), "wb") as f:
    f.write(png())
sp = next((w for w in waves() if w["id"] == "sparkly"), None)
check("folder wave theme with its sprite", sp and sp["assets"] == ["sprite.png"] and sp["variants"][0]["id"] == "sparkly:calm" and sp["variants"][0]["look"]["effects"]["particle"] == "sprite", sp)
st, data, hdrs = req("GET", "/api/waves/sparkly/sprite.png")
check("…sprite served as PNG", st == 200 and data.startswith(b"\x89PNG") and (hdrs.get("content-type") or hdrs.get("Content-Type")) == "image/png", (st, hdrs))
check("other file names aren't served", req("GET", "/api/waves/sparkly/wave.toml")[0] == 404 and req("GET", "/api/waves/sparkly/..%2Fhearth.toml")[0] == 404)
with open(os.path.join(WAVES, "sparkly", "sprite.png"), "wb") as f:
    f.write(b"<svg onload=alert(1)>")
check("a sprite that isn't a PNG: not served, and the theme that needs it is skipped", req("GET", "/api/waves/sparkly/sprite.png")[0] == 404 and not any(w["id"] == "sparkly" for w in waves()))

# ---- broken files are skipped, the rest still listed
with open(os.path.join(WAVES, "broken.toml"), "w") as f:
    f.write('name = "Broken"\n[shape]\nrenderer = "spiral"\n')
ids = [w["id"] for w in waves()]
check("a broken wave theme file is skipped", "broken" not in ids and "hearth" in ids)
check("remove the own one", req("DELETE", "/api/waves/custom-my-leds")[0] == 204)

print(json.dumps({"ok": ok, "fail": fail}))
