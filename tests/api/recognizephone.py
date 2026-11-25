"""Recognition plan phase 2 (server side): a phone (an endpoint sharing its audio) reports what it
plays (InputMeta, HEP 28). It shows on its input and on a zone playing it; an endpoint that
doesn't share audio is ignored; the phone disconnecting clears it."""
import json, os, socket, struct, sys, time, urllib.request

sys.path.insert(0, os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))), "fakes"))
from fake_bridge import frame  # noqa: E402

B = os.environ.get("HEARTH_URL", "http://127.0.0.1:9350")
EP_PORT = int(os.environ.get("HEARTH_EP_PORT", "19374"))
ok = fail = 0


def check(name, cond, info=""):
    global ok, fail
    ok, fail = (ok + 1, fail) if cond else (ok, fail + 1)
    print("PASS" if cond else "FAIL", name, "" if cond else info, flush=True)


def api(path, body=None):
    r = urllib.request.Request(B + path, method="POST" if body is not None else "GET", data=json.dumps(body).encode() if body is not None else None, headers={"content-type": "application/json"})
    with urllib.request.urlopen(r, timeout=10) as res:
        t = res.read()
        return json.loads(t) if t else None


def wait(cond, timeout=8):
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


def phone(pid, name, capture):
    s = socket.create_connection(("127.0.0.1", EP_PORT))
    s.sendall(frame(1, json.dumps({"protocol": 1, "id": pid, "name": name, "version": "test", "playback": False, "capture": capture}).encode()))
    return s


def meta(s, **m):
    s.sendall(frame(28, json.dumps({"dev": "capture", "source": "android", **m}).encode()))


p = phone("pixel-test", "Pixel", True)
inp = wait(lambda: next((i for i in api("/api/inputs") if i["name"].startswith("Pixel")), None))
check("the phone's shared audio is an input", inp, api("/api/inputs"))
iid = inp["id"]
zone = api("/api/zones")[0]
api(f"/api/zones/{zone['id']}/input", {"id": iid})
png = "iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAIAAAD91JpzAAAAFklEQVR4nGP4z8DwHwyBNIQBxlDmfwB/RQ/xp6YScQAAAABJRU5ErkJggg=="
meta(p, title="Podcast Episode", artist="Some Show", album="Season 2", duration_ms=3_600_000, position_ms=120_000, playing=True, player="Pocket Casts", art=png)
r = wait(lambda: (api(f"/api/zones/{zone['id']}").get("recognized")))
check("the zone playing the phone's audio shows what the phone plays", r and r["title"] == "Podcast Episode" and r["artist"] == "Some Show" and r["source"] == "android" and r["player"] == "Pocket Casts" and r.get("art_url"), r)
check("…on the input too", (next(i for i in api("/api/inputs") if i["id"] == iid).get("recognized") or {}).get("title") == "Podcast Episode")

# an endpoint that doesn't share audio can't set anything
q = phone("speaker-only", "Speaker", False)
time.sleep(0.5)
meta(q, title="Sneaky", playing=True)
time.sleep(0.8)
check("an endpoint that doesn't share audio is ignored", api(f"/api/zones/{zone['id']}")["recognized"]["title"] == "Podcast Episode" and not any((i.get("recognized") or {}).get("title") == "Sneaky" for i in api("/api/inputs")))
q.close()

meta(p, title="")
check("an empty report clears it", wait(lambda: api(f"/api/zones/{zone['id']}").get("recognized") is None))
meta(p, title="Back again", playing=True)
check("shown again", wait(lambda: (api(f"/api/zones/{zone['id']}").get("recognized") or {}).get("title") == "Back again"))
p.close()
check("the phone disconnected: cleared", wait(lambda: not any((i.get("recognized") or {}).get("title") == "Back again" for i in api("/api/inputs")) and api(f"/api/zones/{zone['id']}").get("recognized") is None))

print(json.dumps({"failures": fail, "ok": ok}, separators=(",", ":")))
