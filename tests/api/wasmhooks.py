"""Plugins plan, phases 5 and 6: synchronous hooks, plugin routes, plugin databases.
argv: the music folder (a copy of the basic library), the test folder (plugin-data/ is in it).

The plugins folder holds tests/plugins/hooktest (every hook, routes for users, its own
database with two migrations and Hearth's library attached read-only) and
examples/plugins/ratings (album ratings joined with the library). Silent virtual output only.

1. Routes: a plugin's own `/api/plugins/<id>/r/…`, with the user and role passed on.
2. Its database: migrations ran once, its own tables writable; Hearth's library readable,
   while users, settings (kv), sessions and plays (without history.read) are refused, nothing
   in Hearth's database can be written or dropped, ATTACH and pragmas on it are refused.
3. Hooks: search adds results; a scan tags changed tracks; queue_add passes, vetoes, keeps
   some items, and a slow one is skipped; track_start/track_end tell; import changes a draft.
4. Ratings: the example joins its ratings with album titles; only people may rate.
5. Roles: with accounts, a route for users refuses listeners; the user's id reaches it.
6. Removing: without keeping data its database goes, keeping data leaves it.
"""
import json, os, sys, time, urllib.error, urllib.request

B = os.environ.get("HEARTH_URL", "http://127.0.0.1:9350")
MUSIC, WORK = sys.argv[1], sys.argv[2]
DATA = os.path.join(WORK, "plugin-data")
ok = fail = 0
COOKIE = None


def check(name, cond, info=""):
    global ok, fail
    ok, fail = (ok + 1, fail) if cond else (ok, fail + 1)
    print("PASS" if cond else "FAIL", name, "" if cond else info, flush=True)


def call(method, path, body=None, cookie=None):
    h = {"content-type": "application/json"}
    c = cookie or COOKIE
    if c:
        h["cookie"] = c
    r = urllib.request.Request(B + path, method=method, data=json.dumps(body).encode() if body is not None else None, headers=h)
    try:
        with urllib.request.urlopen(r, timeout=30) as res:
            t = res.read()
            ck = [x.split(";")[0] for x in res.headers.get_all("set-cookie") or [] if x.startswith("hearth_session=")]
            return res.status, (json.loads(t) if t else None), (ck[0] if ck else None)
    except urllib.error.HTTPError as e:
        t = e.read()
        try:
            return e.code, json.loads(t) if t else None, None
        except ValueError:
            return e.code, t.decode(errors="replace"), None


def get(path, cookie=None):
    return call("GET", path, cookie=cookie)[1]


def wait(cond, timeout=15):
    end = time.time() + timeout
    while time.time() < end:
        try:
            v = cond()
            if v:
                return v
        except Exception:
            pass
        time.sleep(0.2)
    return None


def plugin(pid):
    return next((p for p in get("/api/plugins")["plugins"] if p["id"] == pid), None)


def kv(pid, key):
    code, r, _ = call("GET", f"/api/plugins/{pid}/storage/shared/{key}")
    return r.get("value") if code == 200 and r else None


def inits():
    return kv("hooktest", "inits") or 0


def settings(**kw):
    """Change hooktest's settings and wait until its backend started again."""
    n = inits()
    call("PUT", "/api/plugins/hooktest", {"settings": kw})
    return wait(lambda: inits() > n, 15)


zone = get("/api/zones")[0]
Z = zone["id"]
album = next(a for a in get("/api/albums") if a["title"] == "First Light")

# ---- switched on
for pid in ("hooktest", "ratings"):
    p = plugin(pid)
    perms = [x["id"] for x in p["permissions"]]
    code, _, _ = call("PUT", f"/api/plugins/{pid}", {"approve": perms, "enabled": True})
    check(f"{pid}: approved and switched on", code == 200, code)
p = plugin("hooktest")
check("Settings → Plugins lists its hooks and routes", set(p["hooks"]) == {"queue_add", "track_start", "track_end", "import", "scan_track", "search"} and p["routes"] == "user", (p.get("hooks"), p.get("routes")))
check("its backend started (and its database with it)", wait(lambda: inits() >= 1), plugin("hooktest").get("backend_error"))
check("…its database file is in plugin-data/", os.path.isfile(os.path.join(DATA, "hooktest.db")), os.listdir(WORK))

# ---- 1. routes
code, r, _ = call("GET", "/api/plugins/hooktest/r/hello?x=1")
check("a route answers through the plugin's http export", code == 200 and r["role"] == "admin" and r["query"] == "x=1", (code, r))
code, r, _ = call("POST", "/api/plugins/hooktest/r/echo", {"a": 1})
check("…with the body and its own status", code == 201 and r == {"got": {"a": 1}}, (code, r))
code, r, _ = call("GET", "/api/plugins/hooktest/r/nothing")
check("…an unknown path is the plugin's 404", code == 404 and "no route" in (r or {}).get("error", ""), (code, r))
code, r, _ = call("GET", "/api/plugins/links/r/x")
check("a plugin without routes (or not there) has none", code == 404, code)

# ---- 2. its database
d = get("/api/plugins/hooktest/r/db")
err =lambda v: isinstance(v, dict) and "error" in v
check("Hearth's tracks are readable", isinstance(d["tracks"], int) and d["tracks"] > 0, d)
check("…and can be joined with albums", d["join"] == d["tracks"], d)
check("users can't be read", err(d["users"]) and "not allowed" in d["users"]["error"], d["users"])
check("…nor settings (kv) or sessions", err(d["settings"]) and err(d["sessions"]), (d["settings"], d["sessions"]))
check("…nor plays without history.read", err(d["plays"]), d["plays"])
check("nothing in Hearth's database can be written or dropped", err(d["write_hearth"]) and err(d["drop_hearth"]), (d["write_hearth"], d["drop_hearth"]))
check("ATTACH and pragmas on Hearth's database are refused", err(d["attach"]) and err(d["pragma"]), (d["attach"], d["pragma"]))
check("its migrations ran, in order", d["migrations"] == 2 and d["seed"] == 1, d)
check("its own tables are writable", d["own_write"] == 1, d["own_write"])

# ---- 3a. search
r = get("/api/search?q=Tone")
pl = r.get("plugins") or []
check("search: a plugin adds its results", pl and pl[0]["plugin"] == "hooktest" and pl[0]["results"][0]["title"] == "Hooked: Tone" and pl[0]["results"][0]["url"] == "#/search", pl)
check("…next to the library's own", len(r["tracks"]) > 0, len(r["tracks"]))
check("…under the plugin's name", bool(pl) and pl[0].get("name") == "Hook test", pl and pl[0].get("name"))
# ---- 3a'. library.write: tags, playlists, favourites through Hearth's API; nothing else
code, lw, _ = call("POST", "/api/plugins/hooktest/r/library", {"album_id": album["id"]})
check("library.write: the plugin tags an album", code == 200 and "ok" in lw["tag"] and any(t["name"] == "From plugin" for t in get(f"/api/tags/of/album/{album['id']}")["tags"]), (code, lw and lw.get("tag")))
check("…makes a playlist and fills it", "ok" in lw["playlist"] and "ok" in lw["add"] and any(p["name"] == "Plugin list" and p["track_count"] > 0 for p in get("/api/playlists")), (lw.get("playlist"), lw.get("add")))
check("…adds a favourite", "ok" in lw["favorite"], lw.get("favorite"))
check("…but may not delete playlists or edit metadata", "can't" in lw["delete_playlist"].get("error", "") and "can't" in lw["metadata"].get("error", "") and any(p["name"] == "Plugin list" for p in get("/api/playlists")), (lw.get("delete_playlist"), lw.get("metadata")))
r = get("/api/search?q=Tone&plugins_only=true")
check("plugins_only: just the plugins' results", r["tracks"] == [] and r["albums"] == [] and (r.get("plugins") or [{}])[0].get("plugin") == "hooktest", {k: len(v) for k, v in r.items()})

# ---- 3b. scan_track
settings(tag="hooked")
f = next(os.path.join(dp, n) for dp, _, fs in os.walk(MUSIC) for n in fs if n.endswith(".flac"))
os.utime(f, (time.time() + 5, time.time() + 5))
call("POST", "/api/library/scan")


def hooked():
    t = next((t for t in get("/api/tags") if t["name"].lower() == "hooked"), None)
    return t and (get(f"/api/tags/{t['id']}") or {})


tag = wait(hooked, 20)
check("a scan: changed tracks go to scan_track, which tags them", tag and len(tag.get("tracks", [])) == 1, tag)

# ---- 3c. queue_add
code, r, _ = call("POST", f"/api/zones/{Z}/queue", {"album_id": album["id"], "mode": "append"})
check("queue_add passing: all queued", code == 200 and r["queued"] == 3, (code, r))
call("DELETE", f"/api/zones/{Z}/queue")
settings(queue="veto")
code, r, _ = call("POST", f"/api/zones/{Z}/queue", {"album_id": album["id"], "mode": "append"})
check("queue_add veto: refused with the plugin's reason", code == 409 and "hooktest says no" in str(r), (code, r))
settings(queue="drop_first")
code, r, _ = call("POST", f"/api/zones/{Z}/queue", {"album_id": album["id"], "mode": "append"})
q = get(f"/api/zones/{Z}")["queue"]
check("queue_add keep: only the items it kept", code == 200 and r["queued"] == 2 and [x["title"] for x in q][-2:] == ["Tone 2", "Tone 3"], (code, r, [x["title"] for x in q]))
call("DELETE", f"/api/zones/{Z}/queue")
settings(queue="slow")
t0 = time.time()
code, r, _ = call("POST", f"/api/zones/{Z}/queue", {"album_id": album["id"], "mode": "append"})
took = time.time() - t0
check("a slow hook is skipped: queued anyway, quickly", code == 200 and r["queued"] == 3 and took < 1.5, (code, r, round(took, 2)))
check("…and noted in its log", wait(lambda: any("too slow" in l for l in plugin("hooktest")["backend_log"]), 5), plugin("hooktest")["backend_log"][-3:])
call("DELETE", f"/api/zones/{Z}/queue")
time.sleep(2.5)  # the slow call ends (its statement stops after 2 s)
settings(queue="pass")

# ---- 3d. track_start / track_end
call("POST", f"/api/zones/{Z}/queue", {"album_id": album["id"], "mode": "replace"})
st = wait(lambda: (lambda s: s if (s["track_start"] or 0) >= 2 and (s["track_end"] or 0) >= 1 else None)(get("/api/plugins/hooktest/r/stats")), 20)
check("track_start and track_end tell the plugin", st, get("/api/plugins/hooktest/r/stats"))
call("POST", f"/api/zones/{Z}/control", {"action": "stop"})

# ---- 3e. import
settings(import_suffix=" (hooked)")
code, dr, _ = call("POST", "/api/drafts/test", {"album": "Hook Album", "album_artist": "Hook Band", "tracks": [{"title": "One", "seconds": 1}]})
check("a draft to import", code == 200 and dr and dr.get("id"), (code, dr))
code, r, _ = call("POST", f"/api/drafts/{dr['id']}/import", {})
check("import: the hook changed the album's name before filing", code == 200 and r and "Hook Album (hooked)" in r.get("folder", "") and os.path.isdir(os.path.join(MUSIC, "Hook Band", "Hook Album (hooked)")), (code, r))

# ---- restart: migrations don't run again
settings(import_suffix="")
d = get("/api/plugins/hooktest/r/db")
check("after a restart: migrations not run again (one seed row)", d["migrations"] == 2 and d["seed"] == 1, d)

# ---- 4. ratings (no accounts yet)
r = get(f"/api/plugins/ratings/r/album/{album['id']}")
check("ratings: the album from Hearth's library, joined", r and r["title"] == "First Light" and r["tracks"] == 3 and r["count"] == 0, r)
code, r, _ = call("PUT", f"/api/plugins/ratings/r/album/{album['id']}", {"stars": 4})
check("…only people can rate", code == 403, (code, r))

# ---- 5. roles
code, _, admin = call("POST", "/api/setup", {"name": "Admin", "password": "admin-pass-1"})
check("accounts set up", code == 200 and admin, code)
COOKIE = admin
call("POST", "/api/users", {"name": "Leo", "role": "listener", "password": "leo-pass-1"})
_, _, leo = call("POST", "/api/login", {"name": "Leo", "password": "leo-pass-1"}, cookie="x=1")
code, r, _ = call("GET", "/api/plugins/hooktest/r/hello")
check("an admin's request carries the person", code == 200 and r["role"] == "admin" and r["user"]["name"] == "Admin", (code, r))
code, r, _ = call("GET", "/api/plugins/hooktest/r/hello", cookie=leo)
check("a listener may not use a plugin listeners aren't allowed", code == 403, (code, r))
for pid in ("hooktest", "ratings"):
    call("PUT", f"/api/plugins/{pid}", {"roles": {"listener": True}})
code, r, _ = call("GET", "/api/plugins/hooktest/r/hello", cookie=leo)
check("…allowed, a route for users still refuses listeners", code == 403 and "only users" in str(r), (code, r))
code, r, _ = call("PUT", f"/api/plugins/ratings/r/album/{album['id']}", {"stars": 4}, cookie=leo)
check("ratings (routes for anyone): a listener rates", code == 200 and r["mine"] == 4, (code, r))
code, r, _ = call("PUT", f"/api/plugins/ratings/r/album/{album['id']}", {"stars": 2})
check("…the admin too: the average of both", code == 200 and r["mine"] == 2 and r["count"] == 2 and abs(r["average"] - 3.0) < 1e-9, (code, r))
top = get("/api/plugins/ratings/r/top")
check("…the best rated, with titles from the library", top and top[0]["title"] == "First Light" and top[0]["count"] == 2, top)

# ---- 6. removing
code, _, _ = call("DELETE", "/api/plugins/ratings?keep_data=true")
check("removed keeping its data: its database stays", code == 200 and os.path.isfile(os.path.join(DATA, "ratings.db")), code)
code, _, _ = call("DELETE", "/api/plugins/hooktest")
check("removed with its data: its database is gone", code == 200 and not os.path.exists(os.path.join(DATA, "hooktest.db")), (code, os.listdir(DATA) if os.path.isdir(DATA) else None))
code, _, _ = call("GET", "/api/plugins/hooktest/r/hello")
check("…and its routes with it", code == 404, code)

print(json.dumps({"ok": ok, "fail": fail}))
