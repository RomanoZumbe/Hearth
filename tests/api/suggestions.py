"""API test "suggestions" (AI plan, phase 1): Review → Suggestions in the core.

1. Filing: shapes are checked (kinds, fields, ids); a suggestion stores what it would change
   and the values before; nothing changes until accepted.
2. Accept: a normal edit (track and album metadata, a speaker's room correction), in the
   change log under the person accepting, and undoable there. Reject: nothing changes.
3. Roles: anyone logged in may file; deciding needs metadata rights (not listeners).
4. Plugin request headers: an allowed header reaches no plugin here, so it's checked in "mcp"."""
import json, os, time, urllib.error, urllib.request

B = os.environ.get("HEARTH_URL", "http://127.0.0.1:9350")
ok = fail = 0


def check(name, cond, info=""):
    global ok, fail
    ok, fail = (ok + 1, fail) if cond else (ok, fail + 1)
    print("PASS" if cond else "FAIL", name, "" if cond else str(info)[:500], flush=True)


def req(path, method="GET", body=None, cookie=None):
    h = {"content-type": "application/json"}
    if cookie:
        h["cookie"] = cookie
    data = json.dumps(body).encode() if body is not None else None
    r = urllib.request.Request(B + path, data=data, method=method, headers=h)
    try:
        res = urllib.request.urlopen(r, timeout=15)
        t = res.read()
        return res.status, (json.loads(t) if t else None), res.headers
    except urllib.error.HTTPError as e:
        t = e.read()
        try:
            return e.code, json.loads(t), e.headers
        except Exception:
            return e.code, None, e.headers


def wait(fn, t=10):
    end = time.time() + t
    while time.time() < end:
        try:
            if fn():
                return True
        except Exception:
            pass
        time.sleep(0.2)
    return False


albums = req("/api/albums")[1]
album = albums[0]
tracks = req(f"/api/albums/{album['id']}")[1]["tracks"]
t1, t2 = tracks[0]["id"], tracks[1]["id"]
meta = lambda t: req(f"/api/tracks/{t}/meta")[1]["current"]

_, _, h = req("/api/setup", "POST", {"name": "Admin", "password": "admin-pass-1"})
admin = h.get("set-cookie").split(";")[0]
for name, role in [("Uma", "user"), ("Leo", "listener")]:
    req("/api/users", "POST", {"name": name, "role": role, "password": f"{name.lower()}-pass-1"}, cookie=admin)
login = lambda n: req("/api/login", "POST", {"name": n, "password": f"{n.lower()}-pass-1"})[2].get("set-cookie").split(";")[0]
uma, leo = login("Uma"), login("Leo")

# ---- filing
bad = [
    ({"kind": "nope", "target": {}, "changes": {}}, "an unknown kind"),
    ({"kind": "metadata", "target": {"kind": "track", "ids": []}, "changes": {"set": {"title": "x"}}}, "no ids"),
    ({"kind": "metadata", "target": {"kind": "track", "ids": [t1]}, "changes": {"set": {"path": "/x"}}}, "a field that can't be edited"),
    ({"kind": "metadata", "target": {"kind": "album", "ids": [album["id"]]}, "changes": {"set": {"title": "x"}}}, "a track field on an album"),
    ({"kind": "metadata", "target": {"kind": "track", "ids": [t1]}, "changes": {"set": {}}}, "nothing to change"),
]
for body, what in bad:
    code, b, _ = req("/api/suggestions", "POST", {**body, "reason": "t"}, cookie=uma)
    check(f"refused: {what}", code == 400, (code, b))
# filing is the safe way to propose a change, so anyone logged in may (a listener too)
code, sl, _ = req("/api/suggestions", "POST", {"kind": "metadata", "target": {"kind": "track", "ids": [t1]}, "changes": {"set": {"genre": "X"}}}, cookie=leo)
check("a listener may file", code == 200 and sl["source"] == "Leo", (code, sl))
check("…but not list", req("/api/suggestions", cookie=leo)[0] == 403)
check("…nor decide", req(f"/api/suggestions/{sl['id']}/reject", "POST", cookie=leo)[0] == 403)
req(f"/api/suggestions/{sl['id']}/reject", "POST", cookie=admin)

title1 = meta(t1)["title"]
code, s, _ = req("/api/suggestions", "POST", {"kind": "metadata", "target": {"kind": "track", "ids": [t1, t2]}, "changes": {"set": {"genre": "Suggested"}}, "reason": "the genre is missing"}, cookie=uma)
check("a user files a suggestion for two tracks", code == 200 and s["status"] == "open" and len(s["before"]) == 2, (code, s))
check("…with the values before", s["before"][0]["id"] == t1 and "genre" in s["before"][0], s.get("before"))
check("…its source is the person", s["source"] == "Uma", s.get("source"))
check("…nothing changed yet", meta(t1).get("genre") != "Suggested")
lst = req("/api/suggestions", cookie=admin)[1]
check("the list counts the open ones", lst["open"] == 1 and lst["suggestions"][0]["id"] == s["id"], lst)
check("a listener can't decide", req(f"/api/suggestions/{s['id']}/accept", "POST", cookie=leo)[0] == 403)

# ---- accept, change log, undo
code, b, _ = req(f"/api/suggestions/{s['id']}/accept", "POST", cookie=admin)
check("accepting edits both tracks", code == 200 and wait(lambda: meta(t1).get("genre") == "Suggested" and meta(t2).get("genre") == "Suggested"), (code, b))
done = next(x for x in req("/api/suggestions?status=all", cookie=admin)[1]["suggestions"] if x["id"] == s["id"])
check("…marked accepted, by whom", done["status"] == "accepted" and done["decided_by"] == "Admin", done)
check("…a second accept: conflict", req(f"/api/suggestions/{s['id']}/accept", "POST", cookie=admin)[0] == 409)
entry = req("/api/changelog?area=metadata", cookie=admin)[1]["entries"][0]
check("the change log has the edit, by the person accepting", entry["who"].startswith("Admin"), entry)
code, b, _ = req(f"/api/changelog/{entry['id']}/undo", "POST", cookie=admin)
check("…and it undoes", code == 200 and wait(lambda: meta(t1).get("genre") != "Suggested"), (code, b))
check("…the title was never touched", meta(t1)["title"] == title1)

# album metadata
code, s2, _ = req("/api/suggestions", "POST", {"kind": "metadata", "target": {"kind": "album", "ids": [album["id"]]}, "changes": {"set": {"year": 1987}}}, cookie=uma)
check("an album suggestion", code == 200, s2)
check("…a user without metadata rights may not accept it", req(f"/api/suggestions/{s2['id']}/accept", "POST", cookie=uma)[0] == 403)
code, b, _ = req(f"/api/suggestions/{s2['id']}/accept", "POST", cookie=admin)
check("…an admin accepts it: the album's tracks change (the album may get a new id)", code == 200 and wait(lambda: str(meta(t1).get("year")) == "1987"), (code, b, meta(t1)))

# reject
code, s3, _ = req("/api/suggestions", "POST", {"kind": "metadata", "target": {"kind": "track", "ids": [t1]}, "changes": {"set": {"title": "Nope"}}}, cookie=uma)
check("reject", req(f"/api/suggestions/{s3['id']}/reject", "POST", cookie=admin)[0] == 200)
check("…nothing changed, marked rejected", meta(t1)["title"] == title1 and next(x for x in req("/api/suggestions?status=rejected", cookie=admin)[1]["suggestions"] if x["id"] == s3["id"]))
check("…can't be accepted afterwards", req(f"/api/suggestions/{s3['id']}/accept", "POST", cookie=admin)[0] == 409)

# room correction
out = req("/api/outputs", cookie=admin)[1][0]["id"]
cur = req(f"/api/outputs/{out}/correction", cookie=admin)[1]
cfg = cur.get("correction") or {}
new = {**cfg, "enabled": not bool(cfg.get("enabled"))}
code, s4, _ = req("/api/suggestions", "POST", {"kind": "correction", "target": {"output": out}, "changes": new, "reason": "try"}, cookie=admin)
check("a room correction suggestion", code == 200, (code, s4))
code, s5, _ = req("/api/suggestions", "POST", {"kind": "correction", "target": {"output": "nope"}, "changes": new}, cookie=admin)
check("…for a speaker that isn't there: accepting fails and it stays open", req(f"/api/suggestions/{s5['id']}/accept", "POST", cookie=admin)[0] in (400, 404)
      and next(x for x in req("/api/suggestions", cookie=admin)[1]["suggestions"] if x["id"] == s5["id"])["status"] == "open")
req(f"/api/suggestions/{s5['id']}/reject", "POST", cookie=admin)
code, b, _ = req(f"/api/suggestions/{s4['id']}/accept", "POST", cookie=admin)
after = req(f"/api/outputs/{out}/correction", cookie=admin)[1]
after = after.get("correction") or {}
check("…accepting applies it", code == 200 and bool(after.get("enabled")) == new["enabled"], (code, b, after))
check("nothing open now", req("/api/suggestions", cookie=admin)[1]["open"] == 0)

print(json.dumps({"ok": ok, "fail": fail}))
