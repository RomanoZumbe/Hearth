"""Pi image phase 5: updates from the server. The real hearth-bridge, started like on the Pi
(the image's hearth-bridge-start, restarted by a small supervisor in place of systemd), with
--update-dir. "Builds" are wrappers around the same bridge that report another version:

* a published build is offered, listed with its checksum and served for download;
* updating: the bridge downloads and checks it, restarts into it and keeps it;
* a build that exits at once, and one that never connects, are given up after three starts:
  back to the previous build, and the server hears about it;
* bridges without --update-dir aren't offered updates."""
import hashlib, json, os, re, shlex, subprocess, sys, threading, time, urllib.error, urllib.request

sys.path.insert(0, os.path.join(os.path.dirname(__file__), "..", "fakes"))
from fake_bridge import FakeBridge  # noqa: E402

B = os.environ.get("HEARTH_URL", "http://127.0.0.1:9350")
EP_PORT = int(os.environ.get("HEARTH_EP_PORT", "19367"))
BUILDS = os.environ["HEARTH_BUILDS"]
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
REAL = os.environ.get("HEARTH_BRIDGE_BIN", ROOT + "/target/release/hearth-bridge")
START = os.path.join(ROOT, "tools/pi-image/stage-hearth/01-hearth/files/hearth-bridge-start")
WORK = sys.argv[1]
TMP = os.path.join(WORK, f"update-{os.getpid()}")
U = os.path.join(TMP, "update")
os.makedirs(U)
os.makedirs(BUILDS, exist_ok=True)
LOG = os.path.join(WORK, "logs", "update-bridge.log")
ok = fail = 0


def check(name, cond, info=""):
    global ok, fail
    ok, fail = (ok + 1, fail) if cond else (ok, fail + 1)
    print("PASS" if cond else "FAIL", name, "" if cond else info, flush=True)


def api(path, body=None):
    r = urllib.request.Request(B + path, method="POST" if body is not None else "GET",
                               data=json.dumps(body).encode() if body is not None else None, headers={"content-type": "application/json"})
    with urllib.request.urlopen(r, timeout=15) as res:
        t = res.read()
        return res.status, (json.loads(t) if t and res.headers.get("content-type", "").startswith("application/json") else t)


def code(path, body=None):
    try:
        return api(path, body)[0]
    except urllib.error.HTTPError as e:
        return e.code


def wait(cond, timeout=10):
    timeout *= int(os.environ.get("HEARTH_SLOW", "1"))  # emulated (qemu) builds are slower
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


def bridge(id="pi"):
    return next((b for b in api("/api/bridges")[1] if b["id"] == id), None)


def online_with(version):
    b = bridge()
    return b if b and b["online"] and b["version"] == version else None


def publish(arch, version, script):
    """A build: a script (file first, then its version, like tools/publish_bridge.sh)."""
    path = os.path.join(BUILDS, f"hearth-bridge-{arch}")
    with open(path, "w") as f:
        f.write(script)
    os.chmod(path, 0o755)
    with open(path + ".version", "w") as f:
        f.write(version + "\n")
    return open(path, "rb").read()


# the bridge as on the Pi: settings file, start script, restarted when it exits
devices = os.path.join(TMP, "devices.json")
json.dump({"outputs": [{"id": "virtual-1", "name": "DAC"}]}, open(devices, "w"))
args = ["--server", f"127.0.0.1:{EP_PORT}", "--name", "Pi", "--id", "pi", "--state", os.path.join(TMP, "state.json"),
        "--update-dir", U, "--no-system-sound", "--no-inputs"]
conf = os.path.join(TMP, "bridge.conf")
open(conf, "w").write(f"HEARTH_ARGS={shlex.quote(shlex.join(args))}\n")
env = dict(os.environ, HEARTH_BRIDGE_CONF=conf, HEARTH_UPDATE_DIR=U, HEARTH_BUILTIN=REAL, HEARTH_FAKE_DEVICES=devices,
           HEARTH_UPDATE_CONFIRM_SECS="4")
env.pop("HEARTH_TEST_VERSION", None)
stop = threading.Event()
starts = []
proc = [None]


def supervise():
    with open(LOG, "a") as log:
        while not stop.is_set():
            starts.append(time.time())
            proc[0] = subprocess.Popen(["sh", START], env=env, stdout=log, stderr=subprocess.STDOUT)
            proc[0].wait()
            time.sleep(0.5)  # systemd: RestartSec


threading.Thread(target=supervise, daemon=True).start()
try:
    b = wait(lambda: (lambda b: b if b and b["online"] else None)(bridge()), 15)
    check("the bridge connects, offering updates", b and "update" in b["features"], b and b["features"])
    arch = b and b["arch"]
    base = re.search(r'\[workspace\.package\]\s*version\s*=\s*"([^"]+)"', open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..", "Cargo.toml")).read()).group(1)
    check("…with its architecture and version (Hearth's one version, a development build here)", arch in ("x86_64", "aarch64") and b["version"].startswith(base), b and (b["arch"], b["version"], base))
    check("nothing published: no update offered", b and b["update"] is None and api("/api/bridge-builds")[1] == [], b and b["update"])
    builtin_version = b and b["version"]

    # publish build A
    data = publish(arch, "9.9.1-a", f'#!/bin/sh\nHEARTH_TEST_VERSION=9.9.1-a exec "{REAL}" "$@"\n')
    builds = api("/api/bridge-builds")[1]
    check("published: listed with size and checksum", builds == [{"arch": arch, "version": "9.9.1-a", "size": len(data), "sha256": hashlib.sha256(data).hexdigest()}], builds)
    b = bridge()
    check("…offered to the bridge", b["update"] == {"version": "9.9.1-a", "size": len(data)}, b["update"])
    st, body = api(f"/bridge/{arch}/hearth-bridge")
    check("…served for download", st == 200 and body == data)
    check("unknown or odd architectures: not found", code("/bridge/sparc/hearth-bridge") == 404 and code("/bridge/..%2F..%2Fetc/hearth-bridge") == 404)

    # update to A
    st, body = api("/api/bridges/pi/update", {})
    check("update asked", st == 202 and body == {"version": "9.9.1-a"}, (st, body))
    b = wait(lambda: online_with("9.9.1-a"), 20)
    check("the bridge restarts with the new build", b is not None, bridge())
    check("…keeps it: confirmed once connected", wait(lambda: not os.path.exists(os.path.join(U, "trying")), 5) and os.path.exists(os.path.join(U, "hearth-bridge")))
    check("…nothing to go back to but the built-in program", not os.path.exists(os.path.join(U, "hearth-bridge.prev")))
    check("…no update offered any more", b and b["update"] is None, b and b["update"])
    check("the log shows download, check and restart", "staged in" in open(LOG).read())

    # build B exits at once: three starts, then back to A
    publish(arch, "9.9.2-b", "#!/bin/sh\necho broken build >&2\nexit 1\n")
    check("a new build is offered", wait(lambda: (bridge()["update"] or {}).get("version") == "9.9.2-b"))
    n0 = len(starts)
    api("/api/bridges/pi/update", {})
    b = wait(lambda: (lambda b: b if b and b["online"] and b["version"] == "9.9.1-a" and len(starts) >= n0 + 4 else None)(bridge()), 30)
    check("a build that doesn't start: back to the previous one", b is not None, (bridge(), len(starts) - n0))
    check("…after three tries", "failed 3 times" in open(LOG).read())
    st = wait(lambda: (bridge() or {}).get("update_status"), 5)
    check("…and the server hears about it", st and st["state"] == "failed" and st["version"] == "9.9.2-b" and "didn't start" in st["message"], st)
    check("…the previous build is the current one again", open(os.path.join(U, "hearth-bridge"), "rb").read() == data)

    # build C runs but never connects: it gives up by itself, then the same
    publish(arch, "9.9.3-c", f'#!/bin/sh\nHEARTH_TEST_VERSION=9.9.3-c exec "{REAL}" --server 127.0.0.1:9 --update-dir "$HEARTH_UPDATE_DIR" --no-system-sound --no-inputs\n')
    wait(lambda: (bridge()["update"] or {}).get("version") == "9.9.3-c")
    n0 = len(starts)
    api("/api/bridges/pi/update", {})
    b = wait(lambda: (lambda b: b if b and b["online"] and b["version"] == "9.9.1-a" and len(starts) >= n0 + 4 else None)(bridge()), 45)
    check("a build that never connects: back to the previous one", b is not None, (bridge(), len(starts) - n0))
    check("…it exited by itself after the trial time", "didn't connect to the server within 4 s" in open(LOG).read())

    # versions compare by SemVer: an older build isn't offered; another build of the same version is
    publish(arch, "1.0.0-old", "#!/bin/sh\nexit 1\n")
    time.sleep(1)
    check("an older build isn't offered (9.9.1-a runs)", (bridge() or {}).get("update") is None, (bridge() or {}).get("update"))
    publish(arch, "9.9.1-a+rebuilt", "#!/bin/sh\nexit 1\n")
    check("…another build of the same version is", wait(lambda: ((bridge() or {}).get("update") or {}).get("version") == "9.9.1-a+rebuilt", 5), (bridge() or {}).get("update"))

    # a bridge without --update-dir
    fb = FakeBridge(EP_PORT, id="plain", name="Plain", outputs=[{"dev": "virtual-1", "name": "DAC", "max_rate": 48000}])
    fb.connected.wait(5)
    time.sleep(0.5)
    p = bridge("plain")
    check("a bridge without --update-dir: no update offered", p and p["update"] is None, p)
    check("…and asking is refused", code("/api/bridges/plain/update", {}) == 400)
    check("…no update message sent", not any(e[0] == "update" for e in fb.log))
    fb.close()
    check("no update for an unknown bridge", code("/api/bridges/nobody/update", {}) in (400, 404))
    check("the built-in version was a plain one", builtin_version is not None and builtin_version != "9.9.1-a")
finally:
    stop.set()
    if proc[0] and proc[0].poll() is None:
        proc[0].terminate()
        proc[0].wait(5)

print(json.dumps({"failures": fail, "ok": ok}, separators=(",", ":")))
