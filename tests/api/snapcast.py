"""Snapcast server (group sync plan, phase 1), with a fake Snapcast client written from the
protocol description (tests/fakes/fake_snapclient.py): the server on and off from Settings,
a client becomes an output, Server Settings / Codec Header / Wire Chunks, time sync, audio
timed exactly like a Hearth bridge card in the same group (same samples, same play time), a
fresh Codec Header after a seek, reconnects, and a port that is taken. Phase 2: FLAC (decoded
with ffmpeg, same audio as the bridge card), switching codec while playing, volume and mute
both ways and remembered per client, sync offset, calibration, a returning client rejoining
its group, and no network announcement in tests."""
import json, os, socket, struct, subprocess, sys, tempfile, time, urllib.request, urllib.error

sys.path.insert(0, os.path.join(os.path.dirname(__file__), "..", "fakes"))
from fake_snapclient import FakeSnapClient  # noqa: E402
from fake_bridge import FakeBridge  # noqa: E402

B = os.environ.get("HEARTH_URL", "http://127.0.0.1:9350")
EP_PORT = int(os.environ.get("HEARTH_EP_PORT", "19360"))
SNAP_PORT = int(os.environ.get("HEARTH_SNAP_PORT", "11704"))
ok = fail = 0


def check(name, cond, info=""):
    global ok, fail
    ok, fail = (ok + 1, fail) if cond else (ok, fail + 1)
    print("PASS" if cond else "FAIL", name, "" if cond else info, flush=True)


def call(method, path, body=None):
    r = urllib.request.Request(B + path, method=method, data=json.dumps(body).encode() if body is not None else None, headers={"content-type": "application/json"})
    with urllib.request.urlopen(r, timeout=15) as res:
        t = res.read()
        return json.loads(t) if t else None


api = lambda path, body=None: call("POST" if body is not None else "GET", path, body)


def status_code(method, path, body=None):
    try:
        call(method, path, body)
        return 200
    except urllib.error.HTTPError as e:
        return e.code


def wait(cond, timeout=10):
    end = time.time() + timeout
    while time.time() < end:
        try:
            v = cond()
            if v:
                return v
        except Exception:
            pass
        time.sleep(0.1)
    return None


def output(oid):
    return next((o for o in api("/api/outputs") if o["id"] == oid), None)


def zone_of(oid):
    return next((z["id"] for z in api("/api/zones") if any(o["id"] == oid for o in z["outputs"])), None)


def zone(zid):
    return next(z for z in api("/api/zones") if z["id"] == zid)


snap = lambda: call("GET", "/api/settings/snapcast")
S1 = "snap:00:11:22:33:44:55"
C = "br:loft:virtual-1"

st = snap()
check("server on from hearth.toml, on its port", st["enabled"] and st["running"] and st["port"] == SNAP_PORT and st["clients"] == [], st)
check("FLAC by default; not announced in tests", st["codec"] == "flac" and st["announce"] is False and st["announced"] is False, st)
r = call("PUT", "/api/settings/snapcast", {"codec": "pcm"})
check("codec switched to PCM without a restart", r["codec"] == "pcm" and r["running"] and r["enabled"] and r["port"] == SNAP_PORT, r)
check("unknown codec refused", status_code("PUT", "/api/settings/snapcast", {"codec": "mp3"}) in (400, 422))

# ---- a client connects
c = FakeSnapClient(SNAP_PORT)
o = wait(lambda: output(S1))
check("client becomes an output named after its host", o and o["name"] == "kitchen-pi" and o["kind"] == "snapcast", o)
check("…in its own zone", wait(lambda: zone_of(S1)))
cl = snap()["clients"]
check("listed as a client", len(cl) == 1 and cl[0]["output_id"] == S1 and cl[0]["host"] == "kitchen-pi" and cl[0]["version"] == "0.0-test" and cl[0]["address"] == "127.0.0.1", cl)
check("Server Settings first", wait(lambda: c.settings) and c.settings[0]["bufferMs"] >= 1000 and c.settings[0]["volume"] == 100 and c.settings[0]["muted"] is False and c.settings[0]["latency"] == 0, c.settings)
check("…as the answer to the Hello (refersTo = its id)", c.settings_refers[:1] == [c.hello_id] and c.hello_id != 0, (c.settings_refers[:1], c.hello_id))
check("then a PCM Codec Header with a RIFF WAVE header", wait(lambda: c.codecs) and c.codecs[0][0] == "pcm" and c.codecs[0][1][:4] == b"RIFF" and c.codecs[0][1][8:12] == b"WAVE", c.codecs[:1])

# ---- time sync, checked against a bridge's own time sync
fb = FakeBridge(EP_PORT, id="loft", name="Loft", outputs=[{"dev": "virtual-1", "name": "DAC", "max_rate": 192000}])
check("fake bridge card online", wait(lambda: output(C), 10))
call("PUT", "/api/bridges/loft/devices/virtual-1", {"format": "s16"})
time.sleep(1.5)
check("Time messages answered", len(c.diffs) >= 5, len(c.diffs))
recent = c.diffs[3:][-10:]  # the first exchanges can wait in the socket while the client is set up
check("…consistently (spread under 2 ms)", recent and max(recent) - min(recent) < 2_000_000, [d - recent[0] for d in recent])
expect = fb.offset - c.offset_ns  # server − monotonic, minus the client's own shift
check("…giving the server's clock (within 1 ms of the bridge's estimate)", abs(c.server_offset() - expect) < 1_000_000, (c.server_offset(), expect))

# ---- playing in a group with the bridge card: same audio at the same time
album = next(a for a in api("/api/albums") if a["title"] == "First Light")
card = fb.cards["virtual-1"]
zs, zc = zone_of(S1), zone_of(C)
api(f"/api/zones/{zs}/group", {"zones": [zc]})
g = zone_of(S1)
check("grouped with the bridge card", g == zone_of(C))
check("a Snapcast client counts as in sync", zone(g)["in_sync"] is True)
n_snap, n_card, n_codec = len(c.chunks), len(card.chunks), len(c.codecs)
api(f"/api/zones/{g}/queue", {"album_id": album["id"], "mode": "replace"})
check("playing", wait(lambda: zone(g)["state"] == "playing" and len(c.chunks) > n_snap + 20 and len(card.chunks) > n_card + 5, 8))
rate = zone(g)["stream"]["sample_rate"]
hdr = c.codecs[-1][1]
check("Codec Header for the stream's rate (16-bit stereo)", struct.unpack_from("<HIIHH", hdr, 22) [1] == rate and struct.unpack_from("<H", hdr, 22)[0] == 2 and struct.unpack_from("<H", hdr, 34)[0] == 16, (rate, hdr[:44]))
sp, cp = c.play_times(n_snap), card.chunks[n_card:]
check("first chunk: same play time as on the bridge card (within 0.1 ms)", abs(sp[0][0] - cp[0][0]) < 100_000, (sp[0][0] - cp[0][0]))
ch = card.configs[-1][1]  # the card gets the source's channels; the client always stereo
mono = lambda x: list(x[0::2]) if ch == 1 else list(x)
check("…and the same samples", mono(sp[0][1])[:400] == list(cp[0][1][:400]), (ch, mono(sp[0][1])[:6], cp[0][1][:6]))
# chunks are contiguous: each starts where the previous ended
gaps = [abs(b[0] - (a[0] + len(a[1]) // 2 * 1e9 / rate)) for a, b in zip(sp, sp[1:40])]
check("chunks follow on without gaps (within 0.05 ms)", max(gaps) < 50_000, max(gaps))
check("chunks are at most 1024 frames", max(len(x[1]) // 2 for x in sp) <= 1024)
# sent ahead of play time, but within the client's buffer
server_now = time.monotonic_ns() + fb.offset
last = c.play_times(len(c.chunks) - 1)[0][0]
check("sent ahead, within bufferMs", 0 < last - server_now < c.buffer_ns(), (last - server_now) / 1e6)
# the same audio throughout: compare a later stretch by play time
late = sp[min(40, len(sp) - 1)]
match = next(((t, s) for t, s in cp if t <= late[0] < t + len(s) // ch * 1e9 / rate), None)
if match:
    i = round((late[0] - match[0]) * rate / 1e9) * ch
    part = list(match[1][i:i + 100])
    check("later audio matches the bridge card at the same play time", part and part == mono(late[1])[:len(part)], (late[0], match[0]))
else:
    check("later audio matches the bridge card at the same play time", False, "no bridge chunk covers it")

# ---- signal path
br = next((b for b in (zone(g).get("signal_path") or {}).get("outputs", []) if b["output_id"] == S1), None)
tr = next((s for s in (br or {}).get("steps", []) if s["kind"] == "transport"), None)
check("signal path: Snapcast transport", tr and tr["label"] == "Snapcast stream · PCM 16-bit", tr)

# ---- FLAC while playing: a new Codec Header, then FLAC frames with the same audio
n_codec = len(c.codecs)
call("PUT", "/api/settings/snapcast", {"codec": "flac"})
check("codec switched to FLAC while playing: new Codec Header", wait(lambda: len(c.codecs) > n_codec and c.codecs[-1][0] == "flac" and len(c.chunks) > c.codecs[-1][2] + 30, 6), [x[0] for x in c.codecs])
fh, at = c.codecs[-1][1], c.codecs[-1][2]
check("…a FLAC stream header (24-bit stereo, the stream's rate)", fh[:4] == b"fLaC" and (int.from_bytes(fh[18:22], "big") >> 12) == rate and ((int.from_bytes(fh[18:22], "big") >> 4) & 31) == 23 and ((int.from_bytes(fh[18:22], "big") >> 9) & 7) == 1, fh[:22])
flac_chunks = c.chunks[at:at + 30]
with tempfile.NamedTemporaryFile(suffix=".flac", delete=False) as f:
    f.write(fh + b"".join(d for _, d in flac_chunks))
    path = f.name
pcm = subprocess.run(["ffmpeg", "-loglevel", "error", "-f", "flac", "-i", path, "-f", "s32le", "-"], capture_output=True).stdout
os.unlink(path)
dec = struct.unpack(f"<{len(pcm) // 4}i", pcm)
span = round((flac_chunks[-1][0] - flac_chunks[0][0]) * rate / 1e9)  # frames before the last chunk
check("…ffmpeg decodes every frame", span < len(dec) // 2 <= span + 1024, (len(dec) // 2, span))
# compare the second FLAC chunk with the bridge card (s16) at the same play time
t0 = flac_chunks[1][0] + c.buffer_ns()
first_len = round((flac_chunks[1][0] - flac_chunks[0][0]) * rate / 1e9)  # frames in the first chunk
seg = [x >> 16 for x in dec[first_len * 2:first_len * 2 + 400:2]]  # left channel, 24 → 16 bits
match = next(((t, s) for t, s in card.chunks if t <= t0 < t + len(s) // ch * 1e9 / rate), None)
if match:
    i = round((t0 - match[0]) * rate / 1e9) * ch
    part = list(match[1][i:i + 200 * ch:ch])
    n = min(len(part), len(seg))
    check("…same audio as the bridge card at the same play time (±1 LSB)", n > 50 and all(abs(a - b) <= 1 for a, b in zip(part[:n], seg[:n])), (part[:5], seg[:5]))
else:
    check("…same audio as the bridge card at the same play time (±1 LSB)", False, "no bridge chunk covers it")
tr = wait(lambda: (lambda b: next((x for x in (b or {}).get("steps", []) if x["kind"] == "transport" and "FLAC" in x["label"]), None))(next((b for b in (zone(g).get("signal_path") or {}).get("outputs", []) if b["output_id"] == S1), None)), 4)
check("signal path: FLAC transport", tr and tr["label"] == "Snapcast stream · FLAC, lossless 24-bit", tr)

# ---- sync offset: the client plays earlier by that much; a seek sends a fresh Codec Header
api(f"/api/outputs/{S1}/sync-offset", {"ms": 40})
n_codec, n_card = len(c.codecs), len(card.chunks)
api(f"/api/zones/{g}/control", {"action": "seek", "position_ms": 2000})
check("seek: new Codec Header, then audio", wait(lambda: len(c.codecs) > n_codec and len(c.chunks) > c.codecs[-1][2] + 5 and len(card.chunks) > n_card + 2, 6), (len(c.codecs), n_codec))
d = (c.chunks[c.codecs[-1][2]][0] + c.buffer_ns()) - card.chunks[n_card][0]
check("sync offset +40 ms: the client plays 40 ms earlier than the bridge card", abs(d + 40_000_000) < 100_000, d / 1e6)
call("DELETE", f"/api/outputs/{S1}/sync-offset")
api(f"/api/zones/{g}/control", {"action": "stop"})

# ---- a returning client rejoins its group
c_old = c
c = FakeSnapClient(SNAP_PORT)
check("reconnect: old connection replaced", wait(lambda: not c_old.alive, 5))
check("…and back in its group with the bridge card", wait(lambda: output(S1) and zone_of(S1) == zone_of(C), 6), (zone_of(S1), zone_of(C)))
api(f"/api/zones/{zone_of(S1)}/ungroup", {})
wait(lambda: zone_of(S1) != zone_of(C))

# ---- volume and mute both ways
api(f"/api/outputs/{S1}/volume", {"volume": 40})
check("volume from Hearth: Server Settings to the client", wait(lambda: c.settings and c.settings[-1]["volume"] == 40, 4), c.settings[-1:])
o = output(S1)
check("…device volume, so no software gain", o["volume"] == 40 and (o.get("volume_control") or "").startswith("Snapcast"), o)
api(f"/api/outputs/{S1}/volume", {"muted": True})
check("mute from Hearth", wait(lambda: c.settings[-1]["muted"] is True, 4))
api(f"/api/outputs/{S1}/volume", {"muted": False})
c.client_info(70, False)
check("volume changed on the client: Hearth follows", wait(lambda: output(S1)["volume"] == 70 and not output(S1)["muted"], 4), output(S1))
c.client_info(70, True)
check("mute on the client: Hearth follows", wait(lambda: output(S1)["muted"], 4))
c.client_info(70, False)
time.sleep(0.3)

# ---- calibration can start on a client
try:
    r = api(f"/api/outputs/{S1}/calibration", {})
    check("calibration can start on a Snapcast client", isinstance(r, dict) and "starts_at" in r, r)
except urllib.error.HTTPError as e:
    check("calibration can start on a Snapcast client", False, (e.code, e.read()[:200]))
time.sleep(7)  # let the calibration signal finish

# ---- reconnecting with the same ID replaces the old connection; a second instance is its own output
c2 = FakeSnapClient(SNAP_PORT)
check("same ID again: old connection closed", wait(lambda: not c.alive, 5))
check("…one output still", wait(lambda: output(S1) and len(snap()["clients"]) == 1))
check("…gets its last volume back", wait(lambda: c2.settings, 3) and c2.settings[0]["volume"] == 70 and c2.settings[0]["muted"] is False and output(S1)["volume"] == 70, c2.settings[:1])
c3 = FakeSnapClient(SNAP_PORT, instance=2)
check("second instance on the same machine: own output", wait(lambda: output(S1 + "-2")) and output(S1 + "-2")["name"] == "kitchen-pi (2)")
c3.close()
check("disconnect: output gone", wait(lambda: not output(S1 + "-2")) and len(snap()["clients"]) == 1)

# ---- switched off, a taken port, back on
r = call("PUT", "/api/settings/snapcast", {"enabled": False, "port": SNAP_PORT})
check("switched off: not running", r["enabled"] is False and r["running"] is False)
check("…clients disconnected, outputs gone", wait(lambda: not c2.alive and not output(S1), 5))
def port_open():
    try:
        socket.create_connection(("127.0.0.1", SNAP_PORT), timeout=1).close()
        return True
    except OSError:
        return False


check("…port closed", wait(lambda: not port_open(), 3))
r = call("PUT", "/api/settings/snapcast", {"enabled": True, "port": EP_PORT})
check("port taken: error shown, not running", r["running"] is False and "port" in (r["error"] or ""), r)
check("port 0 refused", status_code("PUT", "/api/settings/snapcast", {"enabled": True, "port": 0}) == 400)
r = call("PUT", "/api/settings/snapcast", {"enabled": True, "port": SNAP_PORT})
check("back on its port", r["running"] and r["error"] is None, r)
c4 = FakeSnapClient(SNAP_PORT)
check("clients connect again", wait(lambda: output(S1)))
c4.close()
fb.close()

print(json.dumps({"failures": fail, "ok": ok}, separators=(",", ":")))
