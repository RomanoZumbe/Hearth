"""Multi-user phase 4: statistics per person and about the people.

A fixture of plays by three people and a guest (written into the database), then:
- whose listening each one sees: a person their own (others' or everyone's refused), an admin
  their own, everyone's or someone's, a guest the household's;
- exact numbers per person and overall; the Played list per person;
- the People report: who listens how much, top artists side by side, shared favourites, how
  alike two people are (cosine of artist play counts: 85 for this fixture), who starts what
  where; for admins only;
- a play recorded live is the person's who queued it.
"""
import json, os, sqlite3, time, urllib.error, urllib.request

B = os.environ.get("HEARTH_URL", "http://127.0.0.1:9350")
DB = os.environ["HEARTH_DB"]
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
            return e.code, None, e.headers


_, _, h = req("/api/setup", "POST", {"name": "Admin", "password": "admin-pass-1"})
admin = h.get("set-cookie").split(";")[0]
ids = {}
for name, role in [("Uma", "user"), ("Leo", "listener"), ("Vic", "user")]:
    ids[name] = req("/api/users", "POST", {"name": name, "role": role, "password": f"{name.lower()}-pass-1"}, cookie=admin)[1]["id"]
login = lambda n: req("/api/login", "POST", {"name": n, "password": f"{n.lower()}-pass-1"})[2].get("set-cookie").split(";")[0]
uma, leo = login("Uma"), login("Leo")

# ---- the fixture: (person, artist, seconds, zone) × count
now = int(time.time() * 1000)
rows = [("Uma", "Artist A", 200, "Living", 4), ("Uma", "Artist B", 100, "Living", 2), ("Leo", "Artist A", 100, "Kitchen", 3), ("Leo", "Artist C", 100, "Kitchen", 1),
        ("Vic", "Artist D", 100, "Living", 2), (None, "Artist A", 60, "Kitchen", 1)]
db = sqlite3.connect(DB, timeout=10)
# all on one local day (the "days" columns count days): from shortly after midnight today, or,
# in the first 40 minutes of a day, from shortly after midnight yesterday
lt = time.localtime(now / 1000)
day_start = int(time.mktime((lt.tm_year, lt.tm_mon, lt.tm_mday, 0, 0, 0, 0, 0, -1)) * 1000)
t = (day_start if now - day_start > 40 * 60_000 else day_start - 24 * 3600_000) + 60_000
for who, artist, secs, zone, n in rows:
    for _ in range(n):
        db.execute("INSERT INTO plays(kind, started, ended, played_ms, counted, title, artist, album, zone_id, zone_name, outputs, user_id, user_name) VALUES ('library', ?, ?, ?, 1, 'Song', ?, 'Album', ?, ?, '[]', ?, ?)",
                   (t, t + secs * 1000, secs * 1000, artist, f"z-{zone}", zone, ids.get(who), who))
        t += secs * 1000 + 1000
db.commit()
db.close()

summary = lambda c=None, user=None: req("/api/reports/summary?period=all" + (f"&user={user}" if user else ""), cookie=c)
s = summary(uma)[1]
check("a person sees their own listening", s["plays"] == 6 and s["time_ms"] == 1_000_000, s)
check("…also when they name themselves", summary(uma, ids["Uma"])[1]["plays"] == 6)
check("…but not someone else's, nor everyone's", summary(uma, ids["Leo"])[0] == 403 and summary(uma, "all")[0] == 403 and summary(leo, "all")[0] == 403)
check("a listener too sees their own", summary(leo)[1]["plays"] == 4 and summary(leo)[1]["time_ms"] == 400_000)
check("an admin: their own by default (none here), everyone's, or someone's", summary(admin)[1]["plays"] == 0 and summary(admin, "all")[1]["plays"] == 13 and summary(admin, ids["Vic"])[1]["plays"] == 2)
check("a guest sees the household's", summary()[1]["plays"] == 13)
check("a bad user parameter", summary(admin, "nobody")[0] == 400)
top = req("/api/reports/top?period=all&by=artist", cookie=uma)[1]["rows"]
check("top artists of a person", [(r["label"], r["plays"]) for r in top] == [("Artist A", 4), ("Artist B", 2)], top)
lst = req("/api/plays?limit=100", cookie=uma)[1]
check("the Played list: a person's own plays, with their name", len(lst) == 6 and all(p["user_name"] == "Uma" for p in lst), len(lst))
lst = req("/api/plays?limit=100&user=all", cookie=admin)[1]
check("…an admin's 'everyone': all plays, guests' without a name", len(lst) == 13 and sum(1 for p in lst if "user_name" not in p) == 1)
check("years: per person", req("/api/reports/years", cookie=uma)[1]["years"] == [time.localtime().tm_year] and req("/api/reports/years", cookie=admin)[1]["years"] == [])
y = req(f"/api/reports/year?year={time.localtime().tm_year}", cookie=leo)[1]
check("the year in review: a person's own", y["summary"]["plays"] == 4 and y["artists"][0]["label"] == "Artist A", y["summary"])

# ---- the People report
check("only admins compare people", req("/api/reports/people?period=all", cookie=uma)[0] == 403)
code, r, _ = req(f"/api/reports/people?period=all&a={ids['Uma']}&b={ids['Leo']}", cookie=admin)
people = [(p["name"], p["plays"], p["time_ms"], p["artists"], p["days"]) for p in r["people"]]
check("who listens how much (by time): Uma, Leo, Vic, then guests", code == 200 and people == [("Uma", 6, 1_000_000, 2, 1), ("Leo", 4, 400_000, 2, 1), ("Vic", 2, 200_000, 1, 1), (None, 1, 60_000, 1, 1)], people)
check("top artists side by side", r["top"][str(ids["Uma"])] == [{"name": "Artist A", "plays": 4}, {"name": "Artist B", "plays": 2}] and r["top"][str(ids["Leo"])] == [{"name": "Artist A", "plays": 3}, {"name": "Artist C", "plays": 1}], r["top"])
check("shared favourites: Artist A, by two people (guests don't count)", r["shared"] == [{"name": "Artist A", "people": 2, "plays": 7, "names": ["Leo", "Uma"]}], r["shared"])
o = r["overlap"]
check("how alike Uma and Leo are: 85%, sharing Artist A", o["score"] == 85 and o["common"] == [{"name": "Artist A", "a": 4, "b": 3}], o)
added = sorted((x["name"], x["zone"], x["plays"]) for x in r["added"] if x["name"])
check("who starts what where", added == [("Leo", "Kitchen", 4), ("Uma", "Living", 6), ("Vic", "Living", 2)] and any(x["name"] is None and x["zone"] == "Kitchen" for x in r["added"]), r["added"])
check("without two people to compare: no overlap", req("/api/reports/people?period=all", cookie=admin)[1]["overlap"] is None)

# ---- a play recorded live: the person's who queued it
zid = next(o["zone_id"] for o in req("/api/outputs", cookie=admin)[1] if o["kind"] == "null")
album = next(a for a in req("/api/albums", cookie=admin)[1] if a["title"] == "Long Tones")
req(f"/api/zones/{zid}/queue", "POST", {"album_id": album["id"], "mode": "replace"}, cookie=uma)
live = None
for _ in range(40):
    lst = req("/api/plays?limit=5", cookie=uma)[1]
    live = next((p for p in lst if p["title"].startswith("Tone") and not p.get("ended")), None)
    if live:
        break
    time.sleep(0.25)
check("a play recorded live belongs to who queued it", live and live["user_id"] == ids["Uma"] and live["user_name"] == "Uma", live)
check("…and isn't in Leo's history", not any(p["title"].startswith("Tone") for p in req("/api/plays?limit=20", cookie=leo)[1]))
req(f"/api/zones/{zid}/control", "POST", {"action": "stop"}, cookie=admin)

print(json.dumps({"ok": ok, "fail": fail}))
