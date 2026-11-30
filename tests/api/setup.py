"""Release plan, phase 2: a server with no config file, set up only by HEARTH_* variables.

- It starts without hearth.toml, says so in its log, makes its data folder ($HEARTH_DATA), and
  tells where to open it for setup.
- /api/setup/state: a fresh server isn't set up; a name can be given; finishing ends it.
- Music folders added at run time are scanned (and removed again, with their tracks); folders
  from the config can't be removed here; the list says where each comes from.
- The folder browser lists only folders below HEARTH_BROWSE_ROOTS (no hidden ones, nothing
  outside, no `..`, no relative paths), and folders outside can't be added.
- Once there's an admin, folders and the browser are for admins only.
argv: the server's folder (browse/, data/), a music folder to add, the server log, the port.
"""
import json, os, sys, time, urllib.error, urllib.request

B = os.environ.get("HEARTH_URL", "http://127.0.0.1:9350")
BASE, MUSIC, LOG, PORT = sys.argv[1], sys.argv[2], sys.argv[3], sys.argv[4]
BROWSE = os.path.realpath(os.path.join(BASE, "browse"))
ok = fail = 0


def check(name, cond, info=""):
    global ok, fail
    if cond:
        ok += 1
        print("PASS", name)
    else:
        fail += 1
        print("FAIL", name, info)


def req(path, method="GET", body=None, cookie=None):
    h = {"content-type": "application/json"}
    if cookie:
        h["cookie"] = cookie
    r = urllib.request.Request(B + path, data=json.dumps(body).encode() if body is not None else None, method=method, headers=h)
    try:
        res = urllib.request.urlopen(r, timeout=15)
        t = res.read()
        return res.status, (json.loads(t) if t else None), res.headers
    except urllib.error.HTTPError as e:
        t = e.read()
        try:
            return e.code, json.loads(t), e.headers
        except Exception:
            return e.code, t.decode(errors="replace"), e.headers


def wait(cond, t=15):
    end = time.time() + t
    while time.time() < end:
        if cond():
            return True
        time.sleep(0.25)
    return cond()


log = open(LOG).read()
check("no config file: it says so", "config: no file" in log, log[:600])
check("…names the variables it used", "from the environment:" in log and "HEARTH_DATA" in log and "HEARTH_LISTEN" in log)
check("…made its data folder, with the database in it", os.path.isfile(os.path.join(BASE, "data", "hearth.db")))
check("…tells where to open it for setup", f"Open http://127.0.0.1:{PORT} to set up Hearth" in log, [l for l in log.splitlines() if "http://" in l][-3:])

code, st, _ = req("/api/setup/state")
check("a fresh server isn't set up yet", code == 200 and st["done"] is False and st["music_dirs"] == 0 and st["tracks"] == 0 and st["admin"] is True, st)

code, r, _ = req("/api/library/folders")
check("no music folders yet; the browser's roots are listed", code == 200 and r["folders"] == [] and BROWSE in r["roots"], r)

# ---- the folder browser
code, r, _ = req("/api/library/browse")
check("browsing starts at the roots", code == 200 and BROWSE in [d["path"] for d in r["dirs"]], r)
code, r, _ = req(f"/api/library/browse?path={BROWSE}")
check("a root lists its folders, not hidden ones", code == 200 and [d["name"] for d in r["dirs"]] == ["a"] and r["parent"] is None, r)
code, r, _ = req(f"/api/library/browse?path={BROWSE}/a")
check("…one level down, with the way back", code == 200 and [d["name"] for d in r["dirs"]] == ["b"] and r["parent"] == BROWSE, r)
OUTSIDE = os.path.realpath(BASE).replace(os.sep, "/")  # exists, absolute, above the roots
check("nothing outside the roots", req(f"/api/library/browse?path={OUTSIDE}")[0] == 403)
check("…not with .. either", req(f"/api/library/browse?path={BROWSE}/a/../../..")[0] == 400)
check("…and only absolute paths", req("/api/library/browse?path=browse")[0] == 400)

# ---- music folders
check("a folder outside the roots can't be added", req("/api/library/folders", "PUT", {"path": OUTSIDE})[0] == 403)
check("…nor one that doesn't exist", req("/api/library/folders", "PUT", {"path": f"{BROWSE}/nope"})[0] == 400)
code, r, _ = req("/api/library/folders", "PUT", {"path": MUSIC})
check("adding a music folder starts a scan", code == 200 and r["added"] is True and r["path"] == os.path.realpath(MUSIC), r)
check("…its tracks arrive", wait(lambda: req("/api/status")[1]["library"]["tracks"] > 0), req("/api/status")[1])
code, r, _ = req("/api/library/folders")
check("…listed as added here, readable", r["folders"] == [{"path": os.path.realpath(MUSIC), "source": "added", "readable": True}], r)
check("…once", req("/api/library/folders", "PUT", {"path": MUSIC})[1]["added"] is False)
check("with music it counts as set up", req("/api/setup/state")[1]["done"] is True)

# ---- the name and finishing
check("a name: 1 to 60 characters", req("/api/setup/name", "PUT", {"name": "  "})[0] == 400)
code, r, _ = req("/api/setup/name", "PUT", {"name": "Den"})
check("a name is kept (from the next start)", code == 200 and req("/api/setup/state")[1]["name"] == "Den", r)
check("finishing the setup", req("/api/setup/done", "POST")[0] == 200)

# ---- admins only, once there are users
code, _, h = req("/api/setup", "POST", {"name": "Alex", "password": "alex-pass-1"})
admin = (h.get("set-cookie") or "").split(";")[0]
check("an admin is made", code == 200 and admin.startswith("hearth_session="), code)
check("then others don't see the folders", req("/api/library/folders")[0] in (401, 403))
check("…nor browse the server", req(f"/api/library/browse?path={BROWSE}")[0] in (401, 403))
check("…nor add folders", req("/api/library/folders", "PUT", {"path": MUSIC})[0] in (401, 403))
check("the admin still may", req("/api/library/folders", cookie=admin)[0] == 200 and req(f"/api/library/browse?path={BROWSE}", cookie=admin)[0] == 200)

# ---- removing a folder takes its tracks out (the files stay)
time.sleep(1)  # let the first scan end
code, r, _ = req("/api/library/folders", "DELETE", {"path": os.path.realpath(MUSIC)}, cookie=admin)
check("removing an added folder", code == 200 and r["removed"] is True, r)
check("…its tracks leave the library", wait(lambda: req("/api/status", cookie=admin)[1]["library"]["tracks"] == 0), req("/api/status", cookie=admin)[1])
check("…the files stay", any(f.endswith(".flac") or f.endswith(".wav") or f.endswith(".mp3") for f in os.listdir(MUSIC) if os.path.isfile(os.path.join(MUSIC, f))) or any(os.scandir(MUSIC)))
check("an unknown folder can't be removed", req("/api/library/folders", "DELETE", {"path": "/nope"}, cookie=admin)[0] == 404)

print(json.dumps({"ok": ok, "fail": fail}))
