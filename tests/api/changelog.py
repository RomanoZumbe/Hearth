"""Multi-user phase 11: the admin change log, with undo.

- Each kind logged with who, what and the values before and after: settings, permissions,
  metadata (one track, several at once, an album), covers, tags (made, on an item, renamed),
  EQ (presets, the household's assignments, a speaker's EQ), people (secrets hidden), the
  history, playlist deletions.
- Undo for each undoable kind; a bulk edit undoes as one step; a refused undo after a later
  change; an undone change can't be undone twice; people and history changes can't be undone.
- Only admins read it and undo; filters by person, area and time; how long it's kept.
- What isn't logged: playing, someone's own EQ.
"""
import base64, json, os, time, urllib.error, urllib.request

B = os.environ.get("HEARTH_URL", "http://127.0.0.1:9350")
ok = fail = 0
PNG1 = base64.b64decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==")
PNG2 = base64.b64decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8DwHwAFBQIAX8jx0gAAAABJRU5ErkJggg==")


def check(name, cond, info=""):
    global ok, fail
    if cond:
        ok += 1
        print("PASS", name)
    else:
        fail += 1
        print("FAIL", name, info)


def req(path, method="GET", body=None, cookie=None, raw=None, ctype="application/json"):
    h = {"content-type": ctype}
    if cookie:
        h["cookie"] = cookie
    data = raw if raw is not None else (json.dumps(body).encode() if body is not None else None)
    r = urllib.request.Request(B + path, data=data, method=method, headers=h)
    try:
        res = urllib.request.urlopen(r, timeout=20)
        t = res.read()
        try:
            return res.status, (json.loads(t) if t else None), res.headers
        except Exception:
            return res.status, None, res.headers
    except urllib.error.HTTPError as e:
        t = e.read()
        try:
            return e.code, json.loads(t), e.headers
        except Exception:
            return e.code, None, e.headers


_, _, h = req("/api/setup", "POST", {"name": "Admin", "password": "admin-pass-1"})
admin = h.get("set-cookie").split(";")[0]
umaId = req("/api/users", "POST", {"name": "Uma", "role": "user", "password": "uma-pass-1"}, cookie=admin)[1]["id"]
uma = req("/api/login", "POST", {"name": "Uma", "password": "uma-pass-1"})[2].get("set-cookie").split(";")[0]
log = lambda q="": req(f"/api/changelog{q}", cookie=admin)[1]["entries"]
latest = lambda: log()[0]
undo = lambda e: req(f"/api/changelog/{e['id']}/undo", "POST", cookie=admin)

# ---- people: logged, secrets hidden, not undoable
e = latest()
check("adding a person is logged, the password hidden", e["area"] == "people" and e["summary"] == "added Uma" and e["sent"]["password"] == "(hidden)" and e["who"] == "Admin" and not e["undoable"], e)
check("…and can't be undone", undo(e)[0] == 409)
check("only admins read the change log", req("/api/changelog", cookie=uma)[0] == 403)

# ---- settings
req("/api/settings/playback", "PUT", {"replaygain": {"mode": "album", "preamp_db": 3}}, cookie=admin)
e = latest()
check("settings: before and after", e["area"] == "settings" and e["summary"] == "changed the playback settings" and e["before"]["replaygain"]["mode"] == "off" and e["after"]["replaygain"]["mode"] == "album" and e["undoable"], e)
first = e
req("/api/settings/playback", "PUT", {"replaygain": {"mode": "track", "preamp_db": 0}}, cookie=admin)
second = latest()
code, body, _ = undo(first)
check("undoing an older change after a later one: refused, saying why", code == 409 and "changed since" in body["error"], body)
check("undoing the later one", undo(second)[0] == 200 and req("/api/settings/playback", cookie=admin)[1]["replaygain"]["mode"] == "album")
check("…then the older one", undo(first)[0] == 200 and req("/api/settings/playback", cookie=admin)[1]["replaygain"]["mode"] == "off")
code, body, _ = undo(first)
check("…not twice", code == 409 and "already" in body["error"], body)
entries = log()
check("the undone ones say so, and the undo is logged", any(x["id"] == first["id"] and x["undone_by"] == "Admin" and x["undone_at"] for x in entries) and entries[0]["summary"].startswith("undid: changed the playback settings"), entries[:2])

# ---- permissions
m = req("/api/permissions", cookie=admin)[1]["matrix"]
req("/api/permissions", "PUT", {"user": m["user"], "listener": m["listener"] + ["control"]}, cookie=admin)
e = latest()
check("permissions: logged", e["area"] == "permissions" and "control" in e["after"]["matrix"]["listener"] and "control" not in e["before"]["matrix"]["listener"], e)
check("…undone", undo(e)[0] == 200 and "control" not in req("/api/permissions", cookie=admin)[1]["matrix"]["listener"])

# ---- metadata
albums = req("/api/albums", cookie=admin)[1]
album = next(a for a in albums if a["title"] == "First Light")
tracks = req(f"/api/albums/{album['id']}", cookie=admin)[1]["tracks"]
t0, t1 = tracks[0], tracks[1]
req(f"/api/tracks/{t0['id']}/meta", "PATCH", {"set": {"title": "Dawn"}}, cookie=admin)
e = latest()
check("a track's title: logged with before and after, linked to its album", e["area"] == "metadata" and e["summary"] == "edited \"Dawn\" (title)" and e["before"]["tracks"][0]["current"]["title"] == t0["title"] and e["link"] == f"#/album/{album['id']}", e)
check("…undone", undo(e)[0] == 200 and req(f"/api/tracks/{t0['id']}/meta", cookie=admin)[1]["current"]["title"] == t0["title"] and "title" not in req(f"/api/tracks/{t0['id']}/meta", cookie=admin)[1]["edited"])
req("/api/tracks/meta", "PATCH", {"changes": [{"id": t0["id"], "set": {"year": 1999}}, {"id": t1["id"], "set": {"year": 1999, "genre": "Ambient"}}]}, cookie=admin)
e = latest()
check("several tracks at once: one entry", e["summary"].startswith("edited 2 tracks") and len(e["after"]["tracks"]) == 2, e["summary"])
check("…undone as one step", undo(e)[0] == 200 and all(req(f"/api/tracks/{t['id']}/meta", cookie=admin)[1]["edited"] == [] for t in (t0, t1)))
req(f"/api/tracks/{t0['id']}/meta", "PATCH", {"set": {"artist": "Somebody"}}, cookie=admin)
req(f"/api/tracks/{t0['id']}/meta", "PATCH", {"set": {"artist": "Somebody Else"}}, cookie=admin)
req(f"/api/tracks/{t0['id']}/meta", "PATCH", {"reset": ["artist"]}, cookie=admin)
older = log("?area=metadata")[2]
check("a metadata undo after later edits: refused", undo(older)[0] == 409)
aid = req(f"/api/tracks/{t0['id']}", cookie=admin)[1]["album_id"]
req(f"/api/albums/{aid}/meta", "PATCH", {"set": {"year": 2001}}, cookie=admin)
e = latest()
check("an album edit: logged for all its tracks", e["summary"].startswith("edited the album First Light") and len(e["before"]["tracks"]) == len(tracks), e["summary"])
check("…undone", undo(e)[0] == 200 and all(req(f"/api/tracks/{t['id']}/meta", cookie=admin)[1]["edited"] == [] for t in tracks))

# ---- covers
aid = req(f"/api/tracks/{t0['id']}", cookie=admin)[1]["album_id"]
req(f"/api/albums/{aid}/cover", "PUT", raw=PNG1, cookie=admin, ctype="image/png")
e = latest()
check("a new cover: logged", e["area"] == "covers" and e["summary"] == "changed the cover of First Light" and e["before"]["custom"] is False and e["after"]["custom"] is True, e)
req(f"/api/albums/{aid}/cover", "PUT", raw=PNG2, cookie=admin, ctype="image/png")
e2 = latest()
check("undoing the second cover: the first one again (kept with the entry)", undo(e2)[0] == 200 and req(f"/api/albums/{aid}", cookie=admin)[1]["cover"]["custom"] is True
      and req(f"/api/albums/{aid}/art", cookie=admin)[1] is None)
code, _, hd = req(f"/api/albums/{aid}/art", cookie=admin)
data = urllib.request.urlopen(urllib.request.Request(B + f"/api/albums/{aid}/art", headers={"cookie": admin})).read()
check("…the very picture", data == PNG1)
check("undoing the first: the original again", undo(e)[0] == 200 and req(f"/api/albums/{aid}", cookie=admin)[1]["cover"]["custom"] is False)

# ---- tags
tag = req("/api/tags", "POST", {"name": "Morning"}, cookie=admin)[1]
e = latest()
check("making a tag: logged", e["area"] == "tags" and e["summary"] == "made the tag \"Morning\"", e)
made = e
req(f"/api/tags/of/album/{aid}", "POST", {"id": tag["id"]}, cookie=admin)
e = latest()
check("tagging an album: logged", e["summary"] == "tagged First Light with Morning" and e["link"] == f"#/album/{aid}", e)
check("…undone", undo(e)[0] == 200 and not any(t["id"] == tag["id"] for t in req(f"/api/tags/of/album/{aid}", cookie=admin)[1]["tags"]))
req(f"/api/tags/{tag['id']}", "PATCH", {"name": "Dawn songs"}, cookie=admin)
e = latest()
check("renaming a tag: logged", e["summary"] == "renamed the tag \"Morning\" to \"Dawn songs\"", e)
check("…undone", undo(e)[0] == 200 and req(f"/api/tags/{tag['id']}", cookie=admin)[1]["tag"]["name"] == "Morning")
check("undoing making it: gone", undo(made)[0] == 200 and req(f"/api/tags/{tag['id']}", cookie=admin)[0] == 404)

# ---- EQ
flat = lambda p: {"enabled": True, "preamp_db": p, "auto_preamp": False, "bands": []}
p = req("/api/eq/presets", "POST", {"name": "Warm room", "eq": flat(-2)}, cookie=admin)[1]
made = latest()
req(f"/api/eq/presets/{p['id']}", "PATCH", {"eq": flat(-5)}, cookie=admin)
e = latest()
check("changing a preset: logged with its curve before and after", e["summary"] == "changed the EQ preset \"Warm room\"" and e["before"]["eq"]["preamp_db"] == -2 and e["after"]["eq"]["preamp_db"] == -5, e)
check("…undone", undo(e)[0] == 200 and req(f"/api/eq/presets/{p['id']}", cookie=admin)[1]["eq"]["preamp_db"] == -2)
req(f"/api/eq/presets/{p['id']}", "DELETE", cookie=admin)
e = latest()
check("deleting a preset: logged; undo brings it back", e["summary"] == "deleted the EQ preset \"Warm room\"" and undo(e)[0] == 200 and any(x["name"] == "Warm room" for x in req("/api/eq/presets", cookie=admin)[1]))
out = next(o for o in req("/api/outputs", cookie=admin)[1] if o["kind"] == "null")
req("/api/eq/assignments", "PUT", {"album_id": aid, "output_id": out["id"], "eq": flat(-3), "label": "Soft", "mode": "add"}, cookie=admin)
e = latest()
check("the household's album EQ: logged", e["area"] == "eq" and e["summary"].startswith("set the EQ of First Light on") and e["before"].get("none") is True, e)
check("…undone", undo(e)[0] == 200 and req(f"/api/eq/assignments?album_id={aid}", cookie=admin)[1] == [])
n = len(log())
req("/api/eq/assignments", "PUT", {"album_id": aid, "output_id": out["id"], "eq": flat(-1), "label": "Mine", "for": "me"}, cookie=uma)
check("someone's own EQ isn't logged", len(log()) == n)
req(f"/api/outputs/{out['id']}/eq", "PUT", flat(-4), cookie=admin)
e = latest()
check("a speaker's EQ: logged", e["summary"].startswith("changed the EQ of") and e["before"]["eq"] is None and e["after"]["eq"]["preamp_db"] == -4, e)
check("…undone (no EQ again)", undo(e)[0] == 200 and req(f"/api/outputs/{out['id']}/eq", cookie=admin)[1]["eq"] is None)

# ---- playlist deletions
tids = [t["id"] for t in tracks[:2]]
pid = req("/api/playlists", "POST", {"name": "Uma's mix", "track_ids": tids, "visibility": "private"}, cookie=uma)[1]["id"]
req(f"/api/playlists/{pid}", "DELETE", cookie=uma)
e = latest()
check("deleting a playlist: logged with what was in it", e["area"] == "playlists" and e["who"] == "Uma" and e["before"]["track_ids"] == tids and e["undoable"], e)
check("…brought back: its name, owner, privacy and tracks", undo(e)[0] == 200 and any(pl["name"] == "Uma's mix" and pl["owner"] == umaId and pl["visibility"] == "private" and pl["track_count"] == 2 for pl in req("/api/playlists", cookie=uma)[1]))

# ---- history, playing
req("/api/plays?from=0&to=1", "DELETE", cookie=admin)
e = latest()
check("deleting from the history: logged, not undoable", e["area"] == "history" and not e["undoable"], e)
n = len(log())
zid = out["zone_id"]
req(f"/api/zones/{zid}/queue", "POST", {"album_id": album["id"], "mode": "replace"}, cookie=admin)
req(f"/api/zones/{zid}/control", "POST", {"action": "stop"}, cookie=admin)
check("playing isn't logged", len(log()) == n)

# ---- summaries name what they were about (not raw paths and ids)
oname = out["name"]
req(f"/api/outputs/{out['id']}/correction", "PUT", {"enabled": True, "headroom": {"auto": True}, "peq": []}, cookie=admin)
e = log()[0]
check("a speaker's room correction: by the speaker's name", e["summary"] == f"changed the room correction of {oname}", e["summary"])
req(f"/api/outputs/{out['id']}/correction", "DELETE", cookie=admin)
check("…removed", log()[0]["summary"] == f"removed the room correction of {oname}", log()[0]["summary"])
req(f"/api/outputs/{out['id']}/name", "PUT", {"name": "Den speaker"}, cookie=admin)
check("renaming a speaker", log()[0]["summary"] == f"renamed {oname} to \"Den speaker\"", log()[0]["summary"])
req(f"/api/outputs/{out['id']}/name", "PUT", {"name": ""}, cookie=admin)
check("…and its own name back", log()[0]["summary"].startswith("gave ") and log()[0]["summary"].endswith(" its own name back"), log()[0]["summary"])
req("/api/settings/snapcast", "PUT", {"enabled": False}, cookie=admin)
check("a settings page by its name", log()[0]["summary"] == "changed the Snapcast server settings", log()[0]["summary"])
check("no raw route words in any summary", not any("{" in x["summary"] or " id " in f" {x['summary']} " for x in log()), [x["summary"] for x in log()[:12]])
n = len(log())

# ---- filters, keeping
check("by area", log("?area=covers") and all(x["area"] == "covers" for x in log("?area=covers")))
check("by person", log(f"?user={umaId}") and all(x["user_id"] == umaId for x in log(f"?user={umaId}")))
check("by time", log(f"?from={int(time.time() * 1000) + 60000}") == [])
check("how long it's kept: a year by default; 10 days refused; 2 years fine", req("/api/changelog", cookie=admin)[1]["days"] == 365
      and req("/api/changelog/settings", "PUT", {"days": 10}, cookie=admin)[0] == 400 and req("/api/changelog/settings", "PUT", {"days": 730}, cookie=admin)[1]["days"] == 730)

print(json.dumps({"ok": ok, "fail": fail}))
