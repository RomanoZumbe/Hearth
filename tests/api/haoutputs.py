"""Home Assistant players as Hearth outputs (Home Assistant plan, phase 5), against the fake HA
(tests/fakes/fake_ha.py): setting up the address and token (never shown back), testing the
connection, the player list (Hearth's own zones left out, players Hearth drives directly
marked), a player switched on as an output, playing to it (play_media with the stream, which
the fake fetches), volume and mute both ways, stop, a takeover by another app, switching it off.
Nothing reaches a real Home Assistant or a real speaker. argv: fake state file, server log."""
import json, os, sys, time, urllib.error, urllib.request

B = os.environ.get("HEARTH_URL", "http://127.0.0.1:9350")
STATE, LOG = sys.argv[1], sys.argv[2]
HA = "http://127.0.0.1:18700"
TOKEN = "test-ha-token"
ok = fail = 0


def check(name, cond, info=""):
    global ok, fail
    ok, fail = (ok + 1, fail) if cond else (ok, fail + 1)
    print("PASS" if cond else "FAIL", name, "" if cond else info, flush=True)


def api(path, body=None, method=None):
    r = urllib.request.Request(B + path, data=json.dumps(body).encode() if body is not None else None, headers={"content-type": "application/json"}, method=method)
    with urllib.request.urlopen(r, timeout=20) as res:
        t = res.read()
        return json.loads(t) if t else None


def wait(cond, t=10):
    end = time.time() + t
    while time.time() < end:
        try:
            if cond():
                return True
        except Exception:
            pass
        time.sleep(0.2)
    return cond()


fake = lambda: json.load(open(STATE))
calls = lambda svc=None: [c for c in fake()["calls"] if svc is None or c["service"] == svc]
OUT = "ha:media_player.kitchen_echo"
out = lambda: next((o for o in api("/api/outputs") if o["id"] == OUT), None)
zone_of = lambda oid: next((z for z in api("/api/zones") if any(o["id"] == oid for o in z["outputs"])), None)

# ---- not set up yet
i = api("/api/homeassistant")
check("not set up: no address, no token, not connected", i["url"] == "" and not i["token_set"] and not i["connected"], i)

# ---- test the connection before saving
r = api("/api/homeassistant/test", {"url": HA, "token": "wrong"}, "POST")
check("a wrong token is refused", r["ok"] is False and "refused" in r["error"], r)
r = api("/api/homeassistant/test", {"url": HA, "token": TOKEN}, "POST")
check("test connection: version and home name", r == {"ok": True, "version": "2026.11.0", "location": "Test Home"}, r)
try:
    api("/api/homeassistant", {"url": "ha.local:8123", "token": TOKEN}, "PUT")
    check("an address without http:// is refused", False)
except urllib.error.HTTPError as e:
    check("an address without http:// is refused", e.code == 400)

# ---- save and connect
i = api("/api/homeassistant", {"url": HA + "/", "token": TOKEN}, "PUT")
check("saved: address, token set, never shown back", i["url"] == HA and i["token_set"] and TOKEN not in json.dumps(i), i)
check("connects over the WebSocket", wait(lambda: api("/api/homeassistant")["connected"]), api("/api/homeassistant"))
i = api("/api/homeassistant")
check("…its version and home name", i["version"] == "2026.11.0" and i["location"] == "Test Home", i)
ents = {e["entity_id"]: e for e in i["entities"]}
check("players listed, Hearth's own zone left out", set(ents) == {"media_player.kitchen_echo", "media_player.living_sonos"} and i["hidden_hearth"] == 1, list(ents))
check("…a player Hearth drives directly is marked", ents["media_player.living_sonos"]["native"] == "Sonos" and ents["media_player.kitchen_echo"]["native"] is None, ents)
check("…none used as outputs yet", not any(e["enabled"] for e in ents.values()) and out() is None)
check("the token isn't in the log", TOKEN not in open(LOG).read())
r = api("/api/homeassistant/test", {}, "POST")
check("test with the saved address and token", r["ok"] is True, r)

# ---- a player as an output
api("/api/homeassistant/outputs", {"entity_ids": ["media_player.kitchen_echo", "media_player.hearth_den"]}, "PUT")
check("switched on: the player becomes an output", wait(lambda: out() is not None), [o["id"] for o in api("/api/outputs")])
o = out()
check("…kind ha, its HA name, its volume, not sample-synced", o["kind"] == "ha" and o["name"] == "Kitchen Echo" and o["volume"] == 40 and not o["synced"], o)
check("…Hearth's own zone never becomes one", not any(x["id"] == "ha:media_player.hearth_den" for x in api("/api/outputs")))

# ---- play to it
z = zone_of(OUT)["id"]
album = next(a for a in api("/api/albums") if a["title"] == "Long Tones")
api(f"/api/zones/{z}/queue", {"album_id": album["id"], "mode": "replace"})
check("play: HA is told play_media with Hearth's stream", wait(lambda: calls("play_media"), 10), calls())
pm = calls("play_media")[-1] if calls("play_media") else {}
check("…for this player, as music, a WAV stream from Hearth", pm.get("entity_id") == "media_player.kitchen_echo" and pm.get("media_content_type") == "music" and "/stream/" in pm.get("media_content_id", "") and pm["media_content_id"].endswith(".wav"), pm)
check("…the player fetches it: 16-bit WAV with audio", wait(lambda: fake()["streams"].get("media_player.kitchen_echo", {}).get("bytes", 0) > 100_000, 10), fake()["streams"])
st = fake()["streams"]["media_player.kitchen_echo"]
check("…at most 48 kHz", st.get("riff") == "RIFF" and st.get("bits") == 16 and st.get("rate", 0) <= 48000, st)
check("the zone plays", api(f"/api/zones/{z}")["state"] == "playing")

# ---- volume both ways
api(f"/api/outputs/{OUT}/volume", {"volume": 25})
check("volume: volume_set 0.25", wait(lambda: any(abs(c.get("volume_level", -1) - 0.25) < 1e-6 for c in calls("volume_set"))), calls("volume_set"))
api(f"/api/outputs/{OUT}/volume", {"muted": True})
check("mute: volume_mute", wait(lambda: any(c.get("is_volume_muted") is True for c in calls("volume_mute"))), calls("volume_mute"))
api(f"/api/outputs/{OUT}/volume", {"muted": False})
urllib.request.urlopen(f"{HA}/control/volume?entity=media_player.kitchen_echo&level=0.61").read()
check("the volume changed in HA: Hearth follows (61)", wait(lambda: out()["volume"] == 61), out())

# ---- stop
api(f"/api/zones/{z}/control", {"action": "stop"})
check("stop: media_stop", wait(lambda: calls("media_stop")), calls())

# ---- taken over by another app
n = len(calls("play_media"))
api(f"/api/zones/{z}/queue", {"album_id": album["id"], "mode": "replace"})
check("playing again", wait(lambda: len(calls("play_media")) > n and fake()["players"]["media_player.kitchen_echo"]["s"] == "playing", 10), fake()["players"])
time.sleep(1.5)
plays = len(calls("play_media"))
urllib.request.urlopen(f"{HA}/control/takeover?entity=media_player.kitchen_echo").read()
check("taken over by another app: the zone stops using it", wait(lambda: (lambda zz: zz is None or zz["state"] != "playing" or OUT not in [x["id"] for x in zz["outputs"]])(api(f"/api/zones/{z}")), 15), api(f"/api/zones/{z}"))
check("…and Hearth doesn't take it back", len(calls("play_media")) == plays and fake()["players"]["media_player.kitchen_echo"]["media_content_id"] == "spotify:track:other-app", calls()[-3:])

# ---- switched off again
api("/api/homeassistant/outputs", {"entity_ids": []}, "PUT")
check("switched off: the output is gone", wait(lambda: out() is None))

# ---- removing the token disconnects
api("/api/homeassistant", {"url": HA, "token": ""}, "PUT")
check("token removed: not connected", wait(lambda: not api("/api/homeassistant")["connected"]), api("/api/homeassistant"))
check("never logged the token", TOKEN not in open(LOG).read())
print(json.dumps({"ok": ok, "fail": fail}))
