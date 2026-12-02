"""Ripping plan, phase 5: ripping CDs on a bridge.

The real hearth-bridge (or the arm64 build under qemu: HEARTH_BRIDGE_BIN) with a fake drive
(the fake cd-info, cd-paranoia and eject of tests/fakes); the server has no drive of its own.
1. the bridge offers its drive; a known disc rips through it straight into the library, bit
   for bit (the audio comes over the bridge connection raw, in pieces with a CRC), ejected there;
2. the bridge connection drops during a track and comes back: the track is read again and the
   rip finishes, bit for bit;
3. the bridge goes away for good during a rip: the rip fails saying so;
4. cd-info 2.2 answers --version with exit 100 when no disc is in: still found; without
   libcdio's programs the drive is listed but can't rip, until they're installed (no restart).
argv: work dir, music folder."""
import base64, hashlib, json, math, os, signal, struct, subprocess, sys, time, urllib.error, urllib.request

B = os.environ.get("HEARTH_URL", "http://127.0.0.1:9350")
EP_PORT = int(os.environ.get("HEARTH_EP_PORT", "19379"))
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
WORK, MUSIC = sys.argv[1], sys.argv[2]
SLOW = int(os.environ.get("HEARTH_SLOW", "1"))
TMP = os.path.join(WORK, f"bridgecd-{os.getpid()}")
CD, STATUS, DISCIDS, AR = (os.path.join(TMP, x) for x in ("cd", "status", "discids", "ar"))
for d in (CD, STATUS, os.path.join(CD, "fakesr1")):
    os.makedirs(d, exist_ok=True)
DISCIDS, AR = os.environ["RIP_DISCIDS"], os.environ["RIP_AR"]
LOG = os.path.join(WORK, "logs", "bridgecd-bridge.log")
ok = fail = 0


def check(name, cond, info=""):
    global ok, fail
    ok, fail = (ok + 1, fail) if cond else (ok, fail + 1)
    print("PASS" if cond else "FAIL", name, "" if cond else info, flush=True)


def get(p):
    try:
        with urllib.request.urlopen(B + p, timeout=15) as r:
            return json.loads(r.read() or b"null")
    except urllib.error.HTTPError:
        return None


def post(p, body=None):
    r = urllib.request.Request(B + p, method="POST", data=json.dumps(body or {}).encode(), headers={"content-type": "application/json"})
    try:
        with urllib.request.urlopen(r, timeout=15) as res:
            return res.status
    except urllib.error.HTTPError as e:
        return e.code


def wait(cond, timeout=30):
    end = time.time() + timeout * SLOW
    while time.time() < end:
        try:
            v = cond()
            if v:
                return v
        except Exception:
            pass
        time.sleep(0.2)
    return None


def tone(f, sectors):
    return b"".join(struct.pack("<hh", int(math.sin(2 * math.pi * f * i / 44100) * 8000), int(math.sin(2 * math.pi * f * 1.25 * i / 44100) * 7000)) for i in range(sectors * 588))


def wav(pcm):
    return b"RIFF" + struct.pack("<I", 36 + len(pcm)) + b"WAVEfmt " + struct.pack("<IHHIIHH", 16, 1, 2, 44100, 176400, 4, 16) + b"data" + struct.pack("<I", len(pcm)) + pcm


def mb_id(lsns, leadout):
    s = f"01{len(lsns):02X}{leadout + 150:08X}" + "".join(f"{(lsns[i] + 150) if i < len(lsns) else 0:08X}" for i in range(99))
    return base64.b64encode(hashlib.sha1(s.encode()).digest()).decode().replace("+", ".").replace("/", "_").replace("=", "-")


def ar_crc(pcm, first, last):
    w = struct.unpack(f"<{len(pcm) // 4}I", pcm)
    n, v1 = len(w), 0
    for i in range(2939 if first else 0, n - 2940 if last else n):
        v1 = (v1 + w[i] * (i + 1)) & 0xFFFFFFFF
    return v1


def disc(freqs, secs, speed=40, known=False):
    d = os.path.join(CD, "fakesr1")
    sectors = [int(s * 75) for s in secs]
    lsns = [sum(sectors[:i]) for i in range(len(sectors))]
    leadout = sum(sectors)
    pcms = [tone(f, s) for f, s in zip(freqs, sectors)]
    for i, p in enumerate(pcms):
        open(os.path.join(d, f"{i + 1:02d}.wav"), "wb").write(wav(p))
    open(os.path.join(d, "cdinfo.txt"), "w").write("CD-ROM Track List (1 - %d)\n" % len(lsns) + "".join(f"{i + 1:3d}: 00:00:00  {o:06d} audio  false  no    2        no\n" for i, o in enumerate(lsns)) + f"170: 00:00:00  {leadout:06d} leadout\n")
    open(os.path.join(d, "speed"), "w").write(str(speed))
    open(os.path.join(d, "damaged"), "w").write("")
    if known:
        did = mb_id(lsns, leadout)
        json.dump({"releases": [{"id": "rel-bridge", "title": "Bridge Album", "date": "2018", "artist-credit": [{"name": "Bridge Band", "joinphrase": ""}],
                                 "media": [{"position": 1, "discs": [{"id": did}], "tracks": [{"title": f"Song {i + 1}", "position": i + 1} for i in range(len(pcms))]}]}]}, open(os.path.join(DISCIDS, did + ".json"), "w"))
        id1 = sum(lsns) + leadout
        id2 = sum(max(o, 1) * (i + 1) for i, o in enumerate(lsns)) + leadout * (len(lsns) + 1)
        n = sum(sum(int(c) for c in str((o + 150) // 75)) for o in lsns)
        cddb = ((n % 255) << 24) | (((leadout + 150) // 75 - 2) << 8) | len(lsns)
        rec = bytes([len(pcms)]) + struct.pack("<III", id1, id2, cddb) + b"".join(bytes([3]) + struct.pack("<II", ar_crc(p, i == 0, i == len(pcms) - 1), 0) for i, p in enumerate(pcms))
        open(os.path.join(AR, "dBAR-%03d-%08x-%08x-%08x.bin" % (len(pcms), id1, id2, cddb)), "wb").write(rec)
    return pcms


def insert():
    open(os.path.join(STATUS, "fakesr1.inserted"), "w").close()


def take_out():
    p = os.path.join(STATUS, "fakesr1.inserted")
    if os.path.exists(p):
        os.remove(p)


devices = os.path.join(TMP, "devices.json")
json.dump({"outputs": [{"id": "virtual-1", "name": "DAC"}]}, open(devices, "w"))
fake = lambda f: f"python3 {ROOT}/tests/fakes/{f}"
env = dict(os.environ, HEARTH_FAKE_DEVICES=devices, HEARTH_CD_DEVICES="/dev/fakesr1", HEARTH_CD_STATUS_DIR=STATUS, HEARTH_FAKE_CD_DIR=CD,
           HEARTH_CDINFO=fake("fake_cdinfo.py"), HEARTH_CDPARANOIA=fake("fake_cdparanoia.py"), HEARTH_EJECT=fake("fake_eject.py"))
BIN = os.environ.get("HEARTH_BRIDGE_BIN", ROOT + "/target/release/hearth-bridge")


def start_bridge():
    return subprocess.Popen([BIN, "--server", f"127.0.0.1:{EP_PORT}", "--name", "Pi", "--id", "pi", "--state", os.path.join(TMP, "state.json"), "--no-system-sound", "--no-inputs"],
                            env=env, stdout=open(LOG, "a"), stderr=subprocess.STDOUT)


def drive():
    return next((d for d in (get("/api/rips") or {}).get("drives", []) if d["id"].endswith("-fakesr1")), None)


def pcm_of(path):
    return subprocess.run(["ffmpeg", "-v", "error", "-i", path, "-f", "s16le", "-"], capture_output=True).stdout


br = start_bridge()
try:
    b = wait(lambda: next((x for x in get("/api/bridges") if x["id"] == "pi" and x.get("online")), None), 20)
    check("the bridge offers ripping (feature cd)", b and "cd" in b["features"], b and b.get("features"))
    d = wait(drive, 15)
    check("…its drive is listed, named after the bridge, no disc", d and d["name"] == "CD drive fakesr1 on Pi" and not d["disc"] and d["state"] == "idle", d)

    # ---- 1. a known disc through the bridge
    pcms = disc([440, 660], [2, 1.5], known=True)
    insert()
    dest = os.path.join(MUSIC, "Bridge Band", "Bridge Album")
    check("a known disc in the bridge's drive: ripped straight into the library", wait(lambda: drive()["state"] == "done" and os.path.isdir(dest), 40), drive())
    files = sorted(os.listdir(dest)) if os.path.isdir(dest) else []
    check("…bit for bit", files == ["01 Song 1.flac", "02 Song 2.flac"] and all(pcm_of(os.path.join(dest, f)) == p for f, p in zip(files, pcms)), files)
    log = open(os.path.join(CD, "fakesr1", "log")).read().splitlines()
    check("…read on the bridge as raw PCM for the connection (-r N -)", log and all(l.split()[-3:-1][0] == "-r" and l.endswith(" -") for l in log), log[-2:])
    check("…ejected on the bridge", wait(lambda: not os.path.exists(os.path.join(STATUS, "fakesr1.inserted")), 10))
    wait(lambda: not drive()["disc"], 10)

    # ---- 2. the connection drops during a track, and comes back
    pcms = disc([300, 500], [4, 3], speed=2)
    insert()
    check("a rip under way", wait(lambda: (lambda x: x and x["state"] == "ripping" and x.get("job", {}).get("fraction", 0) > 0.1)(drive()), 20), drive())
    br.send_signal(signal.SIGKILL)
    br.wait()
    time.sleep(1)
    check("…the bridge went away: the rip waits for it", wait(lambda: drive() and drive()["state"] == "ripping" and "waiting" in (drive().get("message") or ""), 10), drive())
    br = start_bridge()
    check("…it came back: the rip finishes", wait(lambda: drive() and drive()["state"] == "done", 60), drive())
    dr = next(x for x in get("/api/drafts")["drafts"] if x["kind"] == "rip")
    dr = get(f"/api/drafts/{dr['id']}")
    staging = os.environ["RIP_STAGING"]
    check("…both tracks, bit for bit (the cut-off track read again)", len(dr["tracks"]) == 2 and all(pcm_of(os.path.join(staging, str(dr["id"]), t["file"])) == p for t, p in zip(dr["tracks"], pcms)), dr["tracks"])
    urllib.request.urlopen(urllib.request.Request(B + f"/api/drafts/{dr['id']}", method="DELETE"))
    take_out()
    wait(lambda: drive() and not drive()["disc"], 10)

    # ---- 3. gone for good
    disc([300, 500], [4, 3], speed=2)
    insert()
    wait(lambda: (lambda x: x and x["state"] == "ripping" and x.get("job", {}).get("fraction", 0) > 0.1)(drive()), 20)
    br.send_signal(signal.SIGKILL)
    br.wait()
    dr = wait(lambda: next((x for x in get("/api/drafts")["drafts"] if x["kind"] == "rip" and x["state"] == "problem"), None), 30)
    check("the bridge doesn't come back: the rip fails, and its draft says why", dr and "didn't come back" in (dr.get("problem") or ""), dr)
    check("…and the drive leaves the list once its rip has ended", wait(lambda: drive() is None, 10), drive())

    # ---- 4. what libcdio's programs answer, and a bridge without them
    take_out()
    sh = lambda path, body: (open(path, "w").write("#!/bin/sh\n" + body + "\n"), os.chmod(path, 0o755))
    real_info = fake("fake_cdinfo.py")
    v22 = os.path.join(TMP, "cd-info-2.2")
    sh(v22, 'case " $* " in *" --version "*) echo "cd-info version 2.2.0 (fake)"; echo "No CD-ROM device found."; exit 100;; esac\nexec ' + real_info + ' "$@"')
    env["HEARTH_CDINFO"] = v22
    br = start_bridge()
    d = wait(drive, 20)
    b = next((x for x in get("/api/bridges") if x["id"] == "pi"), None)
    check("cd-info prints its version, then exits 100 (2.2 without a disc): the bridge still rips", b and "cd" in b["features"] and d and not d.get("tools_missing"), (b and b.get("features"), d))
    br.send_signal(signal.SIGTERM)
    br.wait(timeout=10)
    wait(lambda: drive() is None, 10)

    later = os.path.join(TMP, "cd-info-later")  # not there yet
    env["HEARTH_CDINFO"] = later
    br = start_bridge()
    d = wait(lambda: (lambda x: x if x and x.get("tools_missing") else None)(drive()), 20)
    b = next((x for x in get("/api/bridges") if x["id"] == "pi"), None)
    check("no cd-info on the bridge: its drive is still listed, saying the programs are missing", d and b and "cd" not in b["features"], (d, b and b.get("features")))
    disc([440], [2], known=True)
    insert()
    wait(lambda: drive()["disc"], 10)
    time.sleep(3)
    check("…a disc put in isn't ripped", drive()["state"] == "idle", drive())
    code = post(f"/api/rips/{d['id']}/rip")
    check("…and Rip is refused", code >= 400 and drive()["state"] == "idle", (code, drive()))
    sh(later, "exec " + real_info + ' "$@"')
    check("cd-info installed: the bridge finds it by itself (within 30 s)", wait(lambda: not drive().get("tools_missing"), 45), drive())
    check("…the disc that's in waits for Rip", drive()["state"] == "idle" and drive()["disc"], drive())
    check("…which works now", post(f"/api/rips/{d['id']}/rip") == 202 and wait(lambda: drive()["state"] in ("reading", "ripping", "done"), 10), drive())
    wait(lambda: drive()["state"] not in ("reading", "ripping"), 40)
finally:
    try:
        br.send_signal(signal.SIGTERM)
        br.wait(timeout=5)
    except Exception:
        br.kill()

print(json.dumps({"ok": ok, "fail": fail}))
