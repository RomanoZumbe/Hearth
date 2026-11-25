"""Recognition plan phase 1: what plays on a live input, as its source says. The real
hearth-bridge shares (fake) system sound; a fake `busctl` plays the desktop's media players
(MPRIS); the server shows the track on the zone playing the input: title, artist, album, length,
position, the player, the cover (fetched from its address, or sent along for local files).
Pausing, changing tracks, no player, running out, and the bridge going away. Silent: a fake tone
into a virtual output. argv: work dir, fake-source log."""
import json, os, struct, subprocess, sys, time, urllib.error, urllib.request, zlib

B = os.environ.get("HEARTH_URL", "http://127.0.0.1:9350")
EP_PORT = int(os.environ.get("HEARTH_EP_PORT", "19372"))
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
WORK = sys.argv[1]
MPRIS = os.path.join(WORK, f"mpris-{os.getpid()}.json")
STATE = os.path.join(WORK, f"recog-bridge-state-{os.getpid()}.json")
DEVICES = os.path.join(WORK, f"recog-devices-{os.getpid()}.json")
LOG = os.path.join(WORK, "logs", "recognize-bridge.log")
FAKE = "http://127.0.0.1:18610"
TONE = "ffmpeg -loglevel quiet -re -f lavfi -i sine=frequency=440:sample_rate=48000 -ac 2 -f s16le -"
ok = fail = 0


def check(name, cond, info=""):
    global ok, fail
    ok, fail = (ok + 1, fail) if cond else (ok, fail + 1)
    print("PASS" if cond else "FAIL", name, "" if cond else info, flush=True)


def call(method, path, body=None, raw=False):
    r = urllib.request.Request(B + path, method=method, data=json.dumps(body).encode() if body is not None else None, headers={"content-type": "application/json"})
    try:
        with urllib.request.urlopen(r, timeout=15) as res:
            t = res.read()
            return t if raw else (json.loads(t) if t else None)
    except urllib.error.HTTPError as e:
        return None


def wait(cond, timeout=12):
    end = time.time() + timeout
    while time.time() < end:
        try:
            v = cond()
            if v:
                return v
        except Exception:
            pass
        time.sleep(0.25)
    return None


def png(name, size=8):
    h = zlib.crc32(name.encode())
    rgb = bytes([h & 255, (h >> 8) & 255, (h >> 16) & 255])

    def chunk(t, d):
        return struct.pack(">I", len(d)) + t + d + struct.pack(">I", zlib.crc32(t + d) & 0xFFFFFFFF)
    raw = b"".join(b"\x00" + rgb * size for _ in range(size))
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", size, size, 8, 2, 0, 0, 0)) + chunk(b"IDAT", zlib.compress(raw)) + chunk(b"IEND", b"")


def players(*ps):
    with open(MPRIS + ".tmp", "w") as f:
        json.dump({"players": list(ps)}, f)
    os.replace(MPRIS + ".tmp", MPRIS)


spotify = {"name": "org.mpris.MediaPlayer2.spotify", "identity": "Spotify", "status": "Playing", "title": "Song A", "artist": ["Band", "Guest"],
           "album": "Album A", "length_us": 200_000_000, "position_us": 10_000_000, "art": f"{FAKE}/img/spotify-art.png"}
players(spotify)
with open(DEVICES, "w") as f:
    json.dump({"outputs": [{"id": "virtual-1", "name": "Fake DAC"}], "inputs": []}, f)
env = dict(os.environ, HEARTH_FAKE_DEVICES=DEVICES, HEARTH_CAPTURE_CMD=TONE, HEARTH_BUSCTL=os.path.join(ROOT, "tests/fakes/fake_busctl.py"), HEARTH_FAKE_MPRIS=MPRIS)
env.pop("HEARTH_KEY", None)
br = subprocess.Popen([ROOT + "/target/release/hearth-bridge", "--server", f"127.0.0.1:{EP_PORT}", "--name", "Desk", "--state", STATE],
                      env=env, stdout=open(LOG, "a"), stderr=subprocess.STDOUT)
try:
    b = wait(lambda: next((x for x in call("GET", "/api/bridges") if not x["this_server"] and x["name"] == "Desk" and x.get("online")), None), 20)
    check("the bridge connected", b, call("GET", "/api/bridges"))
    bid = b["id"]
    sys_id = f"bi:{bid}:system"
    check("…offering its system sound", wait(lambda: any(i["id"] == sys_id for i in call("GET", "/api/inputs"))))
    zone = next(z for z in call("GET", "/api/zones") if any(o["kind"] == "null" for o in z["outputs"]))
    zid = zone["id"]
    call("POST", f"/api/zones/{zid}/input", {"id": sys_id})
    rec = lambda: (call("GET", f"/api/zones/{zid}") or {}).get("recognized")

    r = wait(lambda: (x := rec()) and x.get("art_url") and x)
    check("the zone playing the input shows the player's track", r and r["title"] == "Song A" and r["artist"] == "Band, Guest" and r["album"] == "Album A", r)
    check("…with length, position, playing, source and player", r and r["duration_ms"] == 200_000 and 9_000 <= r["position_ms"] <= 40_000 and r["playing"] and r["source"] == "mpris" and r["player"] == "Spotify", r)
    art = call("GET", r["art_url"], raw=True) if r else None
    check("…and the cover, fetched from its address and served by Hearth", art == png("spotify-art.png"), (len(art or b""), r))
    inp = next(i for i in call("GET", "/api/inputs") if i["id"] == sys_id)
    check("the inputs list knows it too", (inp.get("recognized") or {}).get("title") == "Song A", inp)

    # a local cover (file://) is sent along by the bridge
    local = png("local-cover", 12)
    path = os.path.join(WORK, f"cover dir {os.getpid()}", "cöver.png")
    os.makedirs(os.path.dirname(path), exist_ok=True)
    open(path, "wb").write(local)
    players({**spotify, "title": "Song B", "artist": ["Band"], "album": "Album B", "position_us": 0, "art": "file://" + urllib.request.pathname2url(path)})
    r = wait(lambda: (x := rec()) and x["title"] == "Song B" and x.get("art_url") and x)
    check("a new track shows within a few seconds", r and r["artist"] == "Band" and r["album"] == "Album B", r)
    check("…its local cover came along with it", r and call("GET", r["art_url"], raw=True) == local, r)

    players({**spotify, "title": "Song B", "artist": ["Band"], "album": "Album B", "status": "Paused", "art": ""})
    check("paused: shown as paused", wait(lambda: (x := rec()) and x["playing"] is False))

    # the playing player wins over a paused one
    players({**spotify, "status": "Paused", "title": "Old"}, {"name": "org.mpris.MediaPlayer2.firefox.instance_1", "identity": "Firefox", "status": "Playing", "title": "A video", "artist": [], "length_us": 0})
    r = wait(lambda: (x := rec()) and x["title"] == "A video" and x)
    check("the player that plays wins over a paused one", r and r["player"] == "Firefox" and r.get("duration_ms") is None, r)

    players()
    check("no player any more: nothing shown", wait(lambda: rec() is None))

    # past its end while the player still says it plays: the player is believed (it keeps
    # reporting); reports run out only when the source goes quiet (unit-tested in recognize.rs)
    players({**spotify, "title": "Short", "length_us": 1_000_000, "position_us": 0})
    check("a short track shows…", wait(lambda: (x := rec()) and x["title"] == "Short"))
    time.sleep(6)
    check("…and stays while the player keeps saying it plays", (rec() or {}).get("title") == "Short")

    # the bridge goes away
    players({**spotify, "title": "Last song"})
    check("shown again", wait(lambda: (x := rec()) and x["title"] == "Last song"))
    br.terminate()
    br.wait(timeout=10)
    check("the bridge gone: nothing shown", wait(lambda: rec() is None))
finally:
    if br.poll() is None:
        br.terminate()

print(json.dumps({"failures": fail, "ok": ok}, separators=(",", ":")))
