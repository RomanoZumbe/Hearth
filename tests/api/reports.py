"""Listening plan phase 2: reports over the listening history. A generated year of plays (2025,
fixed seed) goes straight into the test server's database; every expected number is worked out
here independently and compared exactly: top artists, albums, tracks, genres and a tag category;
hour × weekday, per day and per month; zones, speakers, sources, media, quality; totals,
sessions, the longest session, streaks; filters, periods, measuring by time; bad requests.
The server runs in UTC. argv: the test database."""
import collections, datetime as dt, json, os, random, sqlite3, sys, urllib.error, urllib.request

B = os.environ.get("HEARTH_URL", "http://127.0.0.1:9350")
DB = sys.argv[1]
ok = fail = 0


def check(name, cond, info=""):
    global ok, fail
    ok, fail = (ok + 1, fail) if cond else (ok, fail + 1)
    print("PASS" if cond else "FAIL", name, "" if cond else str(info)[:600], flush=True)


def call(method, path, body=None):
    r = urllib.request.Request(B + path, method=method, data=json.dumps(body).encode() if body is not None else None, headers={"content-type": "application/json"})
    try:
        with urllib.request.urlopen(r, timeout=30) as res:
            t = res.read()
            return res.status, json.loads(t) if t else None
    except urllib.error.HTTPError as e:
        return e.code, None


def get(path):
    return call("GET", path)[1]


# the library: tracks with their albums (and one album tagged in a tag category of its own)
albums = get("/api/albums")
lib = []
for a in albums:
    for t in get(f"/api/albums/{a['id']}")["tracks"]:
        lib.append({"track_id": t["id"], "title": t["title"], "artist": t["artist"], "album": a["title"], "album_artist": a["artist"], "album_id": a["id"], "duration_ms": t["duration_ms"], "codec": t.get("codec"), "rate": t.get("sample_rate"), "bits": t.get("bit_depth")})
st, cat = call("POST", "/api/tags/categories", {"name": "Mood"})
compressed = next(a for a in albums if a["title"] == "Compressed")
st, mood = call("POST", "/api/tags", {"name": "Driving", "category_id": cat["id"]})
call("POST", f"/api/tags/of/album/{compressed['id']}", {"id": mood["id"]})
first_light = next(a for a in albums if a["title"] == "First Light")  # genre Ambient (track tags)

ZONES = [("zone-1", "Living room", [{"id": "null-1", "name": "Shelf", "kind": "null"}]),
         ("zone-2", "Kitchen", [{"id": "null-2", "name": "Radio", "kind": "null"}, {"id": "null-3", "name": "Sub", "kind": "null"}])]
rnd = random.Random(2025)
UTC = dt.timezone.utc
plays = []
t = dt.datetime(2025, 1, 1, 7, 0, tzinfo=UTC)
end = dt.datetime(2026, 1, 1, tzinfo=UTC)
while t < end:
    # listening days with gaps (so streaks and sessions are interesting)
    if rnd.random() < 0.25:
        t = (t + dt.timedelta(days=1)).replace(hour=rnd.choice([7, 12, 18, 21]), minute=rnd.randrange(60))
        continue
    for _ in range(rnd.randint(2, 12)):
        z = rnd.choice(ZONES)
        r = rnd.random()
        dur = None
        if r < 0.7:
            tr = rnd.choice(lib)
            kind = "library"
            p = dict(tr, kind=kind, lossless=1 if (tr["codec"] or "").lower() in ("flac", "alac", "wav") else 0, medium=None)
            dur = tr["duration_ms"] * 40  # pretend the 4 s test tones are longer songs
            p["duration_ms"] = dur
        elif r < 0.85:
            p = {"kind": "radio", "title": f"Song {rnd.randrange(30)}", "artist": rnd.choice(["DJ A", "DJ B"]), "album": "Hearth FM", "album_artist": "", "lossless": 0, "medium": None}
        else:
            p = {"kind": "input", "title": rnd.choice(["Vinyl", "Cassette"]), "artist": "", "album": "Line in", "album_artist": "", "lossless": None,
                 "medium": None, "input_id": "local", "input_name": "Line in"}
            p["medium"] = p["title"].lower()
        played = rnd.choice([5_000, 20_000, 90_000, 180_000, 240_000])
        counted = played >= 30_000 and (dur is None or played * 2 >= dur or played >= 240_000)
        p.update(zone_id=z[0], zone_name=z[1], outputs=json.dumps(z[2]), started=int(t.timestamp() * 1000), played_ms=played, counted=int(counted), skipped=int(not counted))
        p["ended"] = p["started"] + played
        plays.append(p)
        t += dt.timedelta(milliseconds=played + rnd.choice([10_000, 60_000, 600_000, 2_400_000]))
    t = (t + dt.timedelta(days=1)).replace(hour=rnd.choice([7, 12, 18, 21]), minute=rnd.randrange(60))

c = sqlite3.connect(DB, timeout=30)
cols = ["kind", "started", "ended", "played_ms", "counted", "skipped", "track_id", "title", "artist", "album", "album_artist", "album_id", "duration_ms", "zone_id", "zone_name", "outputs",
        "input_id", "input_name", "codec", "rate", "bits", "lossless", "medium"]
c.executemany(f"INSERT INTO plays({', '.join(cols)}) VALUES ({', '.join('?' * len(cols))})", [[p.get(k) for k in cols] for p in plays])
c.commit()
c.close()
print(f"{len(plays)} plays generated", flush=True)
Y = f"from={int(dt.datetime(2025, 1, 1, tzinfo=UTC).timestamp() * 1000)}&to={int(end.timestamp() * 1000)}"


def agg(key, rows, measure="plays"):
    d = collections.defaultdict(lambda: [0, 0])
    for p in rows:
        k = key(p)
        if k is None:
            continue
        d[k][0] += p["counted"]
        d[k][1] += p["played_ms"]
    return d


def top(d, n, measure="plays"):
    i = 0 if measure == "plays" else 1
    return sorted(d.items(), key=lambda kv: (-kv[1][i], -kv[1][1 - i]))[:n]


# ---- top
d = agg(lambda p: p["artist"].strip().lower() or None, plays)
r = get(f"/api/reports/top?by=artist&limit=5&{Y}")["rows"]
check("top artists: counted plays and time, in order", [(x["key"], x["plays"], x["time_ms"]) for x in r] == [(k, v[0], v[1]) for k, v in top(d, 5)], (r[:3], top(d, 3)))
r = get(f"/api/reports/top?by=artist&limit=5&measure=time&{Y}")["rows"]
check("…by listening time", [x["key"] for x in r] == [k for k, _ in top(d, 5, "time")], ([x["key"] for x in r], [k for k, _ in top(d, 5, "time")]))
d = agg(lambda p: None if p["kind"] == "radio" or not p["album"].strip() else (p["album"].strip().lower(), (p["album_artist"] or p["artist"]).strip().lower()), plays)
r = get(f"/api/reports/top?by=album&limit=4&{Y}")["rows"]
check("top albums (no radio), with the album's cover", [x["plays"] for x in r] == [v[0] for _, v in top(d, 4)] and all(x.get("art_url", "").startswith("/api/albums/") for x in r if x["label"] != "Line in"), (r, top(d, 4)))
d = agg(lambda p: str(p["track_id"]) if p.get("track_id") else (p["title"].strip().lower(), p["artist"].strip().lower()), plays)
r = get(f"/api/reports/top?by=track&limit=5&{Y}")["rows"]
check("top tracks", [x["plays"] for x in r] == [v[0] for _, v in top(d, 5)] and r[0]["track_id"], (r[:2], top(d, 2)))
fl = [p for p in plays if p.get("album_id") == first_light["id"]]
r = get(f"/api/reports/top?by=genre&{Y}")["rows"]
amb = next((x for x in r if x["label"] == "Ambient"), None)
check("by genre (from the library's tags): Ambient = First Light's plays", amb and amb["plays"] == sum(p["counted"] for p in fl) and amb["time_ms"] == sum(p["played_ms"] for p in fl), (amb, r))
r = get(f"/api/reports/top?by=tag:{cat['id']}&{Y}")["rows"]
cp = [p for p in plays if p.get("album_id") == compressed["id"]]
check("by a tag category of your own: an album's tag counts for its tracks", r and r[0]["label"] == "Driving" and r[0]["plays"] == sum(p["counted"] for p in cp), r)

# ---- time
loc = lambda p: dt.datetime.fromtimestamp(p["started"] / 1000, UTC)
m = get(f"/api/reports/time?by=hour_weekday&{Y}")
exp = [[0] * 24 for _ in range(7)]
for p in plays:
    exp[loc(p).weekday()][loc(p).hour] += p["counted"]
check("hour × weekday: counted plays per cell (Monday first)", m["plays"] == exp, [(i, h) for i in range(7) for h in range(24) if m["plays"][i][h] != exp[i][h]][:5])
s = get(f"/api/reports/time?by=month&{Y}")["series"]
em = agg(lambda p: loc(p).strftime("%Y-%m"), plays)
check("per month: 12 months with plays and time", [(x["key"], x["plays"], x["time_ms"]) for x in s] == [(k, v[0], v[1]) for k, v in sorted(em.items())], s[:2])
s = get(f"/api/reports/time?by=day&{Y}")["series"]
ed = agg(lambda p: loc(p).strftime("%Y-%m-%d"), plays)
check("per day: every listening day", len(s) == len(ed) and all(x["plays"] == ed[x["key"]][0] for x in s))
s = get(f"/api/reports/time?by=week&{Y}")["series"]
ew = agg(lambda p: (loc(p).date() - dt.timedelta(days=loc(p).weekday())).isoformat(), plays)
check("per week (from its Monday)", [(x["key"], x["plays"]) for x in s] == [(k, v[0]) for k, v in sorted(ew.items())], s[:2])

# ---- places
r = get(f"/api/reports/places?by=zone&{Y}")["rows"]
ez = agg(lambda p: "+".join(sorted(o["id"] for o in json.loads(p["outputs"]))), plays)
check("by zone: each combination of speakers a place of its own, with its name", {x["key"]: (x["label"], x["plays"]) for x in r} == {k: ({"null-1": "Living room", "null-2+null-3": "Kitchen"}[k], v[0]) for k, v in ez.items()}, r)
r = get(f"/api/reports/places?by=speaker&{Y}")["rows"]
es = collections.Counter()
for p in plays:
    for o in json.loads(p["outputs"]):
        es[o["id"]] += p["counted"]
check("by speaker: a play in a group counts for each of its speakers", {x["key"]: x["plays"] for x in r} == dict(es) and next(x for x in r if x["key"] == "null-3")["label"] == "Sub", r)
r = get(f"/api/reports/places?by=source&{Y}")["rows"]
check("by source: library, radio, live inputs", {x["label"]: x["plays"] for x in r} == {{"library": "Library", "radio": "Radio", "input": "Live inputs"}[k]: v[0] for k, v in agg(lambda p: p["kind"], plays).items()}, r)
r = get(f"/api/reports/places?by=medium&{Y}")["rows"]
check("by medium (inputs): vinyl vs. cassette, time included", {x["key"]: (x["plays"], x["time_ms"]) for x in r} == {k: tuple(v) for k, v in agg(lambda p: p["medium"], [p for p in plays if p["kind"] == "input"]).items()}, r)
r = get(f"/api/reports/places?by=quality&{Y}")["rows"]
eq = agg(lambda p: "unknown" if p["lossless"] is None else ("hires" if p["lossless"] and ((p.get("rate") or 0) > 48000 or (p.get("bits") or 0) > 16) else ("lossless" if p["lossless"] else "lossy")), plays)
check("by quality: hi-res, lossless, lossy, unknown", {x["key"]: x["plays"] for x in r} == {k: v[0] for k, v in eq.items()} and any(x["label"] == "Hi-res" for x in r), r)

# ---- summary
sm = get(f"/api/reports/summary?{Y}")
counted = [p for p in plays if p["counted"]]
sessions, longest, cur = 0, 0, None
for p in sorted(plays, key=lambda p: p["started"]):
    if cur and p["started"] - cur[1] <= 30 * 60_000:
        cur = (cur[0], max(cur[1], p["ended"]))
    else:
        if cur:
            longest = max(longest, cur[1] - cur[0])
        sessions += 1
        cur = (p["started"], p["ended"])
longest = max(longest, cur[1] - cur[0])
days = sorted({loc(p).date() for p in counted})
best = run = 0
for i, day in enumerate(days):
    run = run + 1 if i and (day - days[i - 1]).days == 1 else 1
    best = max(best, run)
check("totals: plays, time, skips", (sm["plays"], sm["time_ms"], sm["skips"]) == (len(counted), sum(p["played_ms"] for p in plays), sum(p["skipped"] for p in plays)), sm)
check("…how many artists, albums, tracks, days", sm["artists"] == len({p["artist"].strip().lower() for p in counted if p["artist"].strip()}) and sm["days"] == len(days)
      and sm["tracks"] == len({str(p["track_id"]) if p.get("track_id") else (p["title"].lower(), p["artist"].lower()) for p in counted}), sm)
check("…sessions (a pause over 30 min starts a new one) and the longest", sm["sessions"] == sessions and sm["longest_session"]["ms"] == longest, (sm["sessions"], sessions, sm["longest_session"], longest))
check("…the longest streak of days", sm["streak"]["longest"] == best and sm["streak"]["current"] == 0, (sm["streak"], best))

# ---- filters and periods
r = get(f"/api/reports/top?by=artist&limit=3&zone=zone-2&{Y}")["rows"]
check("filtered by zone", [x["plays"] for x in r] == [v[0] for _, v in top(agg(lambda p: p["artist"].strip().lower() or None, [p for p in plays if p["zone_id"] == "zone-2"]), 3)], r)
r = get(f"/api/reports/summary?kind=radio&{Y}")
check("filtered by source", r["plays"] == sum(p["counted"] for p in plays if p["kind"] == "radio"), r)
r = get(f"/api/reports/summary?medium=vinyl&{Y}")
check("filtered by medium", r["time_ms"] == sum(p["played_ms"] for p in plays if p.get("medium") == "vinyl"), r)
mar = (int(dt.datetime(2025, 3, 1, tzinfo=UTC).timestamp() * 1000), int(dt.datetime(2025, 4, 1, tzinfo=UTC).timestamp() * 1000))
r = get(f"/api/reports/summary?from={mar[0]}&to={mar[1]}")
check("a custom period: March", r["plays"] == sum(p["counted"] for p in plays if mar[0] <= p["started"] < mar[1]), r)
check("named periods: this year has none of 2025's plays", get("/api/reports/summary?period=year")["plays"] == 0 and get("/api/reports/summary?period=all")["plays"] == len(counted))
for path in ["/api/reports/nope", "/api/reports/top?by=colour", "/api/reports/time?by=fortnight", "/api/reports/summary?period=decade", "/api/reports/top?measure=loudness"]:
    st, _ = call("GET", path)
    check(f"refused: {path.split('/api/reports/')[1]}", st == 400, st)

# ---- year in review (phase 4); a few plays in December 2024 first: DJ A was heard before 2025
old = [dict(kind="radio", title="Old song", artist="DJ A", album="Hearth FM", album_artist="", zone_id="zone-1", zone_name="Living room", outputs=json.dumps(ZONES[0][2]),
            started=int(dt.datetime(2024, 12, 20, 20, i, tzinfo=UTC).timestamp() * 1000), played_ms=120_000, counted=1, skipped=0) for i in range(3)]
for p in old:
    p["ended"] = p["started"] + p["played_ms"]
c = sqlite3.connect(DB, timeout=30)
c.executemany(f"INSERT INTO plays({', '.join(cols)}) VALUES ({', '.join('?' * len(cols))})", [[p.get(k) for k in cols] for p in old])
c.commit()
c.close()
check("years with plays, newest first", get("/api/reports/years")["years"] == [2025, 2024], get("/api/reports/years"))
yr = get("/api/reports/year?year=2025")
check("year: its totals are the year's", yr["year"] == 2025 and yr["summary"]["plays"] == len(counted) and yr["summary"]["time_ms"] == sum(p["played_ms"] for p in plays), yr["summary"])
check("…compared with the year before", yr["previous"]["plays"] == 3 and yr["previous"]["time_ms"] == 360_000, yr["previous"])
d = agg(lambda p: p["artist"].strip().lower() or None, plays)
check("…top artists (ten)", [x["key"] for x in yr["artists"]] == [k for k, _ in top(d, 10)], yr["artists"][:3])
check("…top albums, tracks, genres", len(yr["albums"]) >= 1 and len(yr["tracks"]) == 10 and any(g["label"] == "Ambient" for g in yr["genres"]))
arts = {p["artist"].strip().lower() for p in counted if p["artist"].strip()}
check("…new to you: every artist first heard in 2025 (not DJ A)", yr["new_artists"]["count"] == len(arts - {"dj a"}) and all(r["label"] != "DJ A" for r in yr["new_artists"]["rows"]), yr["new_artists"])
nr = yr["new_artists"]["rows"]
check("…new artists ranked by their plays that year", [r["plays"] for r in nr] == sorted([r["plays"] for r in nr], reverse=True) and nr[0]["plays"] == d[nr[0]["label"].strip().lower()][0], nr[:3])
check("…all twelve months", [m["key"] for m in yr["months"]] == [f"2025-{i:02}" for i in range(1, 13)] and [m["plays"] for m in yr["months"]] == [em.get(f"2025-{i:02}", [0])[0] for i in range(1, 13)])
bm = max(em.items(), key=lambda kv: (kv[1][0], kv[1][1]))
check("…the busiest month", yr["top_month"]["key"] == bm[0] and yr["top_month"]["plays"] == bm[1][0], (yr["top_month"], bm))
bd = max(ed.items(), key=lambda kv: (kv[1][0], kv[1][1]))
check("…the busiest day", yr["top_day"]["plays"] == bd[1][0], (yr["top_day"], bd))
eh = [sum(exp[d][h] for d in range(7)) for h in range(24)]
check("…plays per hour of the day and the busiest hour", [x["plays"] for x in yr["hours"]] == eh and yr["top_hour"]["plays"] == max(eh) and eh[yr["top_hour"]["hour"]] == max(eh), (yr["top_hour"], eh))
check("…the busiest weekday", yr["top_weekday"]["plays"] == max(sum(r) for r in exp), yr["top_weekday"])
zc = agg(lambda p: "+".join(sorted(o["id"] for o in json.loads(p["outputs"]))), plays)
check("…favourite zone", yr["top_zone"]["key"] == max(zc.items(), key=lambda kv: (kv[1][0], kv[1][1]))[0], (yr["top_zone"], dict(zc)))
ls = yr["longest_session"]
inside = [p for p in plays if ls["start"] <= p["started"] <= ls["end"]]
check("…the longest session: its length, plays and main artist", ls["ms"] == longest and ls["plays"] == sum(p["counted"] for p in inside), (ls, longest))
check("a year without plays is empty, not an error", get("/api/reports/year?year=2019")["summary"]["plays"] == 0 and get("/api/reports/year?year=2019")["top_month"] is None)
check("…filters work for the year too", get("/api/reports/year?year=2025&kind=radio")["summary"]["plays"] == sum(p["counted"] for p in plays if p["kind"] == "radio"))

print(json.dumps({"failures": fail, "ok": ok}, separators=(",", ":")))
