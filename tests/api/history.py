"""Recognition plan phase 3: the listening history of live inputs. Each track a source reports
becomes an entry (input, zone, title, artist, album, source, player, cover, start, end); a track
that continues stays one entry; the next track closes it, so does nothing playing. Newest first,
paging back, per input; deleting one entry or all of an input; how long it's kept."""
import json, os, socket, sys, time, urllib.error, urllib.request

sys.path.insert(0, os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))), "fakes"))
from fake_bridge import frame  # noqa: E402

B = os.environ.get("HEARTH_URL", "http://127.0.0.1:9350")
EP_PORT = int(os.environ.get("HEARTH_EP_PORT", "19375"))
ok = fail = 0


def check(name, cond, info=""):
    global ok, fail
    ok, fail = (ok + 1, fail) if cond else (ok, fail + 1)
    print("PASS" if cond else "FAIL", name, "" if cond else info, flush=True)


def call(method, path, body=None, raw=False):
    r = urllib.request.Request(B + path, method=method, data=json.dumps(body).encode() if body is not None else None, headers={"content-type": "application/json"})
    try:
        with urllib.request.urlopen(r, timeout=10) as res:
            t = res.read()
            return res.status, (t if raw else (json.loads(t) if t else None))
    except urllib.error.HTTPError as e:
        return e.code, None


def get(path):
    return call("GET", path)[1]


def wait(cond, timeout=8):
    end = time.time() + timeout
    while time.time() < end:
        try:
            v = cond()
            if v:
                return v
        except Exception:
            pass
        time.sleep(0.15)
    return None


def phone(pid, name):
    s = socket.create_connection(("127.0.0.1", EP_PORT))
    s.sendall(frame(1, json.dumps({"protocol": 1, "id": pid, "name": name, "version": "test", "playback": False, "capture": True}).encode()))
    return s


def meta(s, **m):
    s.sendall(frame(28, json.dumps({"dev": "capture", "source": "android", "playing": True, **m}).encode()))


p = phone("pixel-hist", "Pixel")
iid = wait(lambda: next(i["id"] for i in get("/api/inputs") if i["name"].startswith("Pixel")))
zone = get("/api/zones")[0]
call("POST", f"/api/zones/{zone['id']}/input", {"id": iid})
time.sleep(0.5)
q = f"/api/history?input={urllib.request.quote(iid)}"

meta(p, title="Track A", artist="Band", album="LP", position_ms=1000, player="Spotify")
h = wait(lambda: (x := get(q)) and len(x) == 1 and x)
e = h[0] if h else {}
check("a reported track becomes an entry: input, zone, title, artist, album, source, player", e.get("title") == "Track A" and e["artist"] == "Band" and e["album"] == "LP" and e["source"] == "android" and e["player"] == "Spotify"
      and e["input_id"] == iid and e["input_name"].startswith("Pixel") and zone["name"] in e["zones"], e)
check("…still open while it plays", e.get("ended") is None and e.get("started") > 0, e)
meta(p, title="Track A", artist="Band", album="LP", position_ms=31000, player="Spotify")
time.sleep(0.6)
check("the same track continuing stays one entry", len(get(q)) == 1)

png = "iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAIAAAD91JpzAAAAFklEQVR4nGP4z8DwHwyBNIQBxlDmfwB/RQ/xp6YScQAAAABJRU5ErkJggg=="
meta(p, title="Track B", artist="Band", album="LP", art=png)
h = wait(lambda: (x := get(q)) and len(x) == 2 and x[0].get("art_url") and x)
check("the next track: a new entry, newest first, with its cover", h and h[0]["title"] == "Track B" and h[1]["title"] == "Track A", h)
check("…and the first one closed", h and h[1].get("ended") and h[1]["ended"] >= h[1]["started"], h and h[1])
st, art = call("GET", h[0]["art_url"], raw=True) if h else (0, b"")
check("…its cover is served", st == 200 and art.startswith(b"\x89PNG"), st)
meta(p, title="")
check("nothing plays any more: the entry closes", wait(lambda: get(q)[0].get("ended")))

# paging
for i in range(5):
    meta(p, title=f"Song {i}", artist="Mix")
    time.sleep(0.25)
wait(lambda: len(get(q)) == 7)
first = get(q + "&limit=3")
nxt = get(q + f"&limit=3&before={first[-1]['started']}")
check("paging: 3 newest, then the 3 before them", [x["title"] for x in first] == ["Song 4", "Song 3", "Song 2"] and [x["title"] for x in nxt] == ["Song 1", "Song 0", "Track B"], ([x["title"] for x in first], [x["title"] for x in nxt]))

# a second input keeps its own history
p2 = phone("tablet-hist", "Tablet")
iid2 = wait(lambda: next(i["id"] for i in get("/api/inputs") if i["name"].startswith("Tablet")))
meta(p2, title="Tablet song", artist="Other")
wait(lambda: get(f"/api/history?input={urllib.request.quote(iid2)}"))
allh = get("/api/history")
check("each input its own; all of them together without a filter", len(get(f"/api/history?input={urllib.request.quote(iid2)}")) == 1 and len(get(q)) == 7 and len(allh) == 8 and allh[0]["title"] == "Tablet song", len(allh))

# deleting
one = get(q)[1]
st, _ = call("DELETE", f"/api/history/{one['id']}")
check("one entry deleted", st == 204 and len(get(q)) == 6 and call("GET", f"/api/history/{one['id']}")[0] == 404, st)
st, r = call("DELETE", q)
# (besides the 6 tracks, the gaps with nothing reported were recorded as listening sessions)
check("all of an input deleted; the other input keeps its own", st == 200 and r["deleted"] >= 6 and get(q) == [] and len(get(f"/api/history?input={urllib.request.quote(iid2)}")) == 1, r)
st, _ = call("DELETE", "/api/history")
check("deleting everything needs an input named", st == 400, st)

# how long it's kept
check("kept forever by default", get("/api/history/settings") == {"days": 0})
st, r = call("PUT", "/api/history/settings", {"days": 30})
check("set to 30 days; today's entries stay", st == 200 and r == {"days": 30} and len(get("/api/history")) == 1, r)
st, _ = call("PUT", "/api/history/settings", {"days": -1})
check("a negative number is refused", st == 400, st)

p.close()
p2.close()
check("the phones gone: their entries are closed", wait(lambda: all(x.get("ended") for x in get("/api/history"))))
print(json.dumps({"failures": fail, "ok": ok}, separators=(",", ":")))
