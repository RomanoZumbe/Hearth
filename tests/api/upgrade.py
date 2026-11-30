"""Upgrade path (finalization plan, phase 3): a database made by the previous release opened by
this server. argv: OLD_BIN OLD_WEB NEW_BIN NEW_WEB WORK MUSIC ROOT

1. The previous release (0.9.0-rc.1, from its release archive) starts on a fresh database and
   is set up through its API the way a household would: accounts (password, PIN), a device token
   and an API token, the permission matrix and zone limits, guests off, playlists, favourites,
   tags, album edits, EQ presets and a speaker's EQ and correction, buffers, zone and speaker
   names, a hidden speaker, a volume range, alarms, radio stations, playback/history/change log
   settings, an appearance profile and a theme, announcement settings, a plugin switched on
   with a stored value, and played tracks (silent virtual outputs only).
2. Everything is read back through the API, and the old server stops.
3. This server starts on the same database: the migrations run (no errors, the schema at least
   as new), every table keeps its rows, every value read in step 2 reads the same (new fields
   may be added), logins, PINs, sessions and tokens still work, and the old settings still
   apply (the matrix, zone limits, guests off, the hidden speaker).
"""
import json, os, shutil, signal, socket, sqlite3, subprocess, sys, time, urllib.error, urllib.parse, urllib.request

OLD_BIN, OLD_WEB, NEW_BIN, NEW_WEB, WORK, MUSIC, ROOT = sys.argv[1:8]
ok = fail = 0


def check(name, cond, info=""):
    global ok, fail
    if cond:
        ok += 1
        print("PASS", name)
    else:
        fail += 1
        print("FAIL", name, str(info)[:2500])


def free_port():
    s = socket.socket()
    s.bind(("127.0.0.1", 0))
    p = s.getsockname()[1]
    s.close()
    return p


PORT = free_port()
B = f"http://127.0.0.1:{PORT}"
D = os.path.join(WORK, f"upgrade-{os.getpid()}")
shutil.rmtree(D, ignore_errors=True)
os.makedirs(os.path.join(D, "plugins"))
shutil.copytree(os.path.join(ROOT, "examples/plugins/links"), os.path.join(D, "plugins/links"))
shutil.copytree(os.path.join(ROOT, "themes"), os.path.join(D, "themes"))


def config(web):
    lines = [f'listen = "127.0.0.1:{PORT}"', f'music_dirs = ["{MUSIC}/basic", "{MUSIC}/long"]', f'database = "{D}/hearth.db"', f'web_root = "{web}"',
             f'themes_dir = "{D}/themes"', f'plugins_dir = "{D}/plugins"', "null_outputs = 2", "local_outputs = false", "upnp = false", "mpd = false", "cast = false",
             "capture = false", "inputs = false", "online_artwork = false", "online_info = false", "online_genres = false", "artist_news = false",
             "audio_analysis = false", "endpoint_port = 0", "snapcast_announce = false", "mdns_announce = false", "update_check = false", "rescan_minutes = 0",
             f'bridge_builds = "{D}/no-bridge-builds"']
    path = os.path.join(D, "hearth.toml")
    open(path, "w").write("\n".join(lines) + "\n")
    return path


def start(binary, web, log):
    env = dict(os.environ, HEARTH_PLAYS_SCALE="100", HEARTH_CD_DEVICES="", HEARTH_UPDATE_CHECK="false")
    p = subprocess.Popen([binary, "--config", config(web)], stdout=open(log, "w"), stderr=subprocess.STDOUT, env=env, cwd=D)
    for _ in range(150):
        try:
            urllib.request.urlopen(B + "/api/status", timeout=1)
            break
        except Exception:
            time.sleep(0.2)
    time.sleep(1.5)  # the first scan
    return p


def stop(p):
    p.send_signal(signal.SIGTERM)
    try:
        p.wait(15)
    except subprocess.TimeoutExpired:
        p.kill()
        p.wait()


def req(path, method="GET", body=None, cookie=None, bearer=None):
    h = {"content-type": "application/json"}
    if cookie:
        h["cookie"] = cookie
    if bearer:
        h["authorization"] = f"Bearer {bearer}"
    data = json.dumps(body).encode() if body is not None else (b"{}" if method != "GET" else None)
    r = urllib.request.Request(B + path, data=data, method=method, headers=h)
    try:
        res = urllib.request.urlopen(r, timeout=15)
        t = res.read()
        try:
            return res.status, (json.loads(t) if t else None), res.headers
        except ValueError:
            return res.status, None, res.headers
    except urllib.error.HTTPError as e:
        t = e.read()
        try:
            return e.code, json.loads(t), e.headers
        except ValueError:
            return e.code, None, e.headers


def login(body):
    code, _, h = req("/api/login", "POST", body)
    return (h.get("set-cookie") or "").split(";")[0] if code == 200 else None


# ---------- 1. the previous release, set up like a household
old = start(OLD_BIN, OLD_WEB, os.path.join(WORK, "logs", "upgrade-old.log"))
st = req("/api/status")[1] or {}
check(f"the previous release starts ({st.get('version')})", st.get("version", "").startswith("0.9.0-rc.1"), st)
code, _, h = req("/api/setup", "POST", {"name": "Ada", "password": "ada-pass-1"})
admin = (h.get("set-cookie") or "").split(";")[0]
A = {"cookie": admin}
done = {}  # what the old server accepted (only that is compared)


def do(label, path, method, body=None, auth=None):
    code, b, _ = req(path, method, body, **(auth or A))
    done[label] = code in (200, 201, 204)
    if not done[label]:
        print("note: the previous release refused", label, code, b)
    return b


do("user Uma", "/api/users", "POST", {"name": "Uma", "role": "user", "password": "uma-pass-1", "pin": "4321"})
do("listener Leo", "/api/users", "POST", {"name": "Leo", "role": "listener", "password": "leo-pass-1"})
uma = login({"name": "Uma", "password": "uma-pass-1"})
leo = login({"name": "Leo", "password": "leo-pass-1"})
dev = (do("device token", "/api/devices", "POST", {"label": "Kitchen Pi"}) or {}).get("token")
tok = (do("API token", "/api/me/tokens", "POST", {"label": "Home Assistant"}) or {}).get("token")
perms = req("/api/permissions", cookie=admin)[1]
matrix = {"user": sorted(set(perms["matrix"]["user"])), "listener": sorted(set(perms["matrix"]["listener"]) | {"control"})}
do("permission matrix", "/api/permissions", "PUT", matrix)
outs = sorted([o for o in req("/api/outputs", cookie=admin)[1] if o["kind"] == "null"], key=lambda o: o["id"])
o1, o2 = outs[0], outs[1]
enc = lambda s: urllib.parse.quote(s, safe="")
do("zone limits", "/api/zone-limits", "PUT", {"rules": [{"who": "role:listener", "output": o1["id"], "control": False}]})
albums = req("/api/albums", cookie=admin)[1]
alb = next(a for a in albums if a["track_count"] >= 2)
tracks = req(f"/api/albums/{alb['id']}", cookie=admin)[1]["tracks"]
pl = do("a shared playlist", "/api/playlists", "POST", {"name": "Old list", "track_ids": [t["id"] for t in tracks], "visibility": "shared"}) or {}
do("Uma's private playlist", "/api/playlists", "POST", {"name": "Uma's own", "track_ids": [tracks[0]["id"]]}, {"cookie": uma})
do("Uma's favourite", "/api/favorites", "POST", {"kind": "album", "id": alb["id"]}, {"cookie": uma})
cats = req("/api/tags/categories", cookie=admin)[1]
tag = do("a tag", "/api/tags", "POST", {"name": "Upgrade tag", "category_id": cats[0]["id"], "color": "#aa3355"}) or {}
if tag.get("id"):
    do("a tagged album", f"/api/tags/of/album/{alb['id']}", "POST", {"id": tag["id"]})
do("an album edit", f"/api/albums/{alb['id']}/meta", "PATCH", {"set": {"year": 1999}})
do("a track edit", f"/api/tracks/{tracks[0]['id']}/meta", "PATCH", {"set": {"title": "Renamed in rc.1"}})
flat = lambda p: {"enabled": True, "preamp_db": p, "auto_preamp": False, "bands": [{"kind": "low_shelf", "freq": 120, "gain_db": 3, "q": 0.7, "enabled": True}]}
do("an EQ preset", "/api/eq/presets", "POST", {"name": "Warm room", "eq": flat(-2)})
do("a speaker's EQ", f"/api/outputs/{enc(o1['id'])}/eq", "PUT", flat(-3))
do("a speaker's correction", f"/api/outputs/{enc(o1['id'])}/correction", "PUT", {"enabled": True, "headroom": {"auto": True}, "peq": []})
do("a speaker's buffer", f"/api/outputs/{enc(o1['id'])}/buffer", "PUT", {"mode": "stable"})
do("a zone name", f"/api/zones/{o1['zone_id']}/name", "POST", {"name": "Den"})
do("a zone icon", f"/api/zones/{o1['zone_id']}/icon", "POST", {"icon": "radio"})
do("a speaker's name", f"/api/outputs/{enc(o2['id'])}/name", "PUT", {"name": "Spare"})
do("a volume range", f"/api/outputs/{enc(o1['id'])}/range", "POST", {"min": 5, "max": 80})
do("an alarm", "/api/alarms", "POST", {"time": "06:45", "days": [1, 2, 3, 4, 5], "outputs": [o1["id"]], "source": {"kind": "album", "id": alb["id"]}, "volume": 20, "fade_s": 6, "enabled": False})
do("a radio station", "/api/radio/stations", "POST", {"uuid": "upgrade-1", "name": "Upgrade FM", "url": "http://127.0.0.1:9/stream", "favicon": ""})
do("playback settings", "/api/settings/playback", "PUT", {"replaygain": {"mode": "album", "preamp_db": -2}})
do("history settings", "/api/history/settings", "PUT", {"days": 30})
do("change log settings", "/api/changelog/settings", "PUT", {"days": 400})
prof = do("an appearance profile", "/api/appearance/profiles", "POST", {"name": "Kitchen screen"}) or {}
do("a theme", "/api/themes", "POST", {"name": "Upgrade theme", "variant": "dark", "colors": {"bg": "#101010", "bg-raised": "#202020", "text": "#eeeeee", "accent": "#ff8800"}, "look": {}})
do("announcement settings", f"/api/zones/{o1['zone_id']}/announce/settings", "PUT", {"mode": "pause", "duck_db": -15, "chime": False, "volume": 25})
links = next((p for p in req("/api/plugins", cookie=admin)[1]["plugins"] if p["id"] == "links"), None)
do("a plugin switched on", "/api/plugins/links", "PUT", {"approve": [x["id"] if isinstance(x, dict) else x for x in (links or {}).get("permissions", [])], "enabled": True})
do("a plugin's stored value", "/api/plugins/links/storage/shared/links", "PUT", {"value": [{"label": "Old", "url": "https://example.org"}]})
do("Uma's preferences", "/api/me/prefs", "PUT", {"zone": o1["zone_id"]}, {"cookie": uma})
do("hiding a speaker", f"/api/outputs/{enc(o2['id'])}/enabled", "POST", {"enabled": False})
# a few plays (silent virtual output; plays count after a moment with HEARTH_PLAYS_SCALE)
req(f"/api/zones/{o1['zone_id']}/queue", "POST", {"album_id": alb["id"], "mode": "replace"}, cookie=admin)
time.sleep(4)
req(f"/api/zones/{o1['zone_id']}/control", "POST", {"action": "next"}, cookie=admin)
time.sleep(3)
req(f"/api/zones/{o1['zone_id']}/control", "POST", {"action": "stop"}, cookie=admin)
time.sleep(1)
do("guests off", "/api/settings/access", "PUT", {"guests": False})
check(f"the previous release took the household's setup ({len(done)} changes)", all(done.values()), [k for k, v in done.items() if not v])

# ---------- 2. everything read back
READS = ["/api/users", "/api/devices", "/api/permissions", "/api/zone-limits", "/api/settings/access", "/api/playlists", f"/api/playlists/{pl.get('id')}",
         "/api/tags", "/api/tags/categories", f"/api/tags/of/album/{alb['id']}", f"/api/albums/{alb['id']}", f"/api/tracks/{tracks[0]['id']}/meta",
         "/api/eq/presets", f"/api/outputs/{enc(o1['id'])}/eq", f"/api/outputs/{enc(o1['id'])}/correction", f"/api/outputs/{enc(o1['id'])}/buffer",
         "/api/alarms", "/api/radio/stations", "/api/settings/playback", "/api/history/settings", "/api/appearance/profiles", f"/api/zones/{o1['zone_id']}/announce/settings",
         "/api/plugins/links/storage/shared/links", "/api/plays?limit=50", "/api/library/stats", "/api/changelog?limit=500"]
USER_READS = ["/api/favorites", "/api/playlists", "/api/me"]
before = {p: req(p, cookie=admin)[:2] for p in READS}
before_user = {p: req(p, cookie=uma)[:2] for p in USER_READS}
before_outputs = {o["id"]: o for o in req("/api/outputs", cookie=admin)[1]}
before_zones = {z["id"]: z for z in req("/api/zones", cookie=admin)[1]}
theme_ids = lambda: sorted(t["id"] for t in req("/api/themes", cookie=admin)[1])
before_themes = theme_ids()
stop(old)
# a copy of the old database as it was (with what its write-ahead log holds), for counting rows
src = sqlite3.connect(os.path.join(D, "hearth.db"))
dst = sqlite3.connect(os.path.join(D, "hearth-rc1.db"))
src.backup(dst)
dst.close()
src.close()


def tables(path):
    c = sqlite3.connect(f"file:{path}?mode=ro", uri=True)
    t = {r[0]: c.execute(f'SELECT count(*) FROM "{r[0]}"').fetchone()[0] for r in c.execute("SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%'")}
    schema = c.execute("SELECT value FROM meta WHERE key = 'schema'").fetchone() if "meta" in t else None
    c.close()
    return t, int(schema[0]) if schema else None


old_tables, old_schema = tables(os.path.join(D, "hearth-rc1.db"))

# ---------- 3. this server on the same database
new_log = os.path.join(WORK, "logs", "upgrade-new.log")
new = start(NEW_BIN, NEW_WEB, new_log)
try:
    st = req("/api/status", cookie=admin)[1] or {}
    check(f"this server starts on the old database ({st.get('version')})", bool(st.get("version")) and not st.get("version", "").startswith("0.9.0-rc.1-dev+0") and st.get("authorized") is True, st)
    log = open(new_log).read()
    errors = [l for l in log.splitlines() if " ERROR " in l]
    check("…the migrations run without errors (log)", not errors, errors[:5])
    new_tables, new_schema = tables(os.path.join(D, "hearth.db"))
    check(f"…the schema is at least as new (rc.1: {old_schema}, now: {new_schema})", new_schema is not None and old_schema is not None and new_schema >= old_schema)
    VOLATILE_TABLES = {"sessions"}  # logins may be tidied (expired ones)
    lost = {t: (n, new_tables.get(t)) for t, n in old_tables.items() if t not in VOLATILE_TABLES and (new_tables.get(t) is None or new_tables[t] < n)}
    check(f"…every table keeps its rows ({len(old_tables)} tables)", not lost, lost)

    # logins and tokens
    check("Ada's password still works", login({"name": "Ada", "password": "ada-pass-1"}) is not None)
    check("Uma's PIN still works (home network)", login({"name": "Uma", "pin": "4321"}) is not None)
    check("an old session cookie still works", (req("/api/me", cookie=uma)[1] or {}).get("who", {}).get("kind") == "user")
    check("the device token still works", req("/api/zones", bearer=dev)[0] == 200 if dev else False)
    check("the API token still works", (req("/api/me", bearer=tok)[1] or {}).get("who", {}).get("kind") == "user" if tok else False)

    # every value read before reads the same (new keys may be added)
    VOLATILE = {"last_seen", "last_used", "expires", "position_ms", "elapsed_ms", "updated", "started", "now_playing", "state", "seen", "age_s", "ago",
                "playing", "listeners", "online", "connected", "version", "sessions", "analysis", "scanning", "art_version", "image_version", "cover_version"}

    def same(a, b, path="", out=None):
        """Every key and value of a also in b (b may have more keys)."""
        out = [] if out is None else out
        if isinstance(a, dict) and isinstance(b, dict):
            for k, v in a.items():
                if k in VOLATILE:
                    continue
                if k not in b:
                    out.append(f"{path}.{k}: gone")
                else:
                    same(v, b[k], f"{path}.{k}", out)
        elif isinstance(a, list) and isinstance(b, list):
            if all(isinstance(x, dict) and "id" in x for x in a) and all(isinstance(x, dict) and "id" in x for x in b):
                bi = {str(x["id"]): x for x in b}
                for x in a:
                    if str(x["id"]) not in bi:
                        out.append(f"{path}[id={x['id']}]: gone")
                    else:
                        same(x, bi[str(x["id"])], f"{path}[id={x['id']}]", out)
            elif len(a) != len(b):
                out.append(f"{path}: {len(a)} items before, {len(b)} now")
            else:
                for i, (x, y) in enumerate(zip(a, b)):
                    same(x, y, f"{path}[{i}]", out)
        elif a != b:
            out.append(f"{path}: {json.dumps(a)[:80]} before, {json.dumps(b)[:80]} now")
        return out

    diffs = []
    for p, (code, body) in before.items():
        code2, body2 = req(p, cookie=admin)[:2]
        if code != code2:
            diffs.append(f"{p}: {code} before, {code2} now")
        elif code == 200:
            diffs += [f"{p}{d}" for d in same(body, body2)]
    for p, (code, body) in before_user.items():
        code2, body2 = req(p, cookie=uma)[:2]
        diffs += [f"{p} (Uma){d}" for d in same(body, body2)] if code == code2 == 200 else ([f"{p} (Uma): {code} → {code2}"] if code != code2 else [])
    check(f"everything set up before reads the same ({len(before) + len(before_user)} reads)", not diffs, "\n".join(diffs[:40]))
    outs_now = {o["id"]: o for o in req("/api/outputs", cookie=admin)[1]}
    od = [d for oid, o in before_outputs.items() for d in (same(o, outs_now.get(oid, {}), f"[{oid}]") if oid in outs_now else [f"{oid} gone"])]
    check("the speakers: names, hidden, volume ranges, the same", not od, od[:10])
    zones_now = {z["id"]: z for z in req("/api/zones", cookie=admin)[1]}
    zd = [f"{zid}: {z.get('name')} → {zones_now.get(zid, {}).get('name')}" for zid, z in before_zones.items() if zones_now.get(zid, {}).get("name") != z.get("name") or zones_now.get(zid, {}).get("icon") != z.get("icon")]
    check("the zones' names and icons, the same", not zd, zd)
    themes_now = theme_ids()
    check("the themes, incl. the one made in the app", set(before_themes) <= set(themes_now), set(before_themes) - set(themes_now))

    # the old settings still apply
    leo_can = (req("/api/me", cookie=leo)[1] or {}).get("can", [])
    check("the matrix applies: listeners may skip", "control" in leo_can, leo_can)
    code, b, _ = req(f"/api/zones/{o1['zone_id']}/control", "POST", {"action": "play"}, cookie=leo)
    check("the zone limit applies: the Den is view only for listeners", code == 403 and b.get("limit") is True, (code, b))
    check("guests off still applies", req("/api/albums")[0] == 401)
    check("the hidden speaker stays hidden", outs_now.get(o2["id"], {}).get("enabled") is False)
    check("the plugin is still on", any(p["id"] == "links" and p["enabled"] for p in req("/api/plugins", cookie=admin)[1]["plugins"]))
finally:
    stop(new)

print(json.dumps({"ok": ok, "fail": fail}))
