"""Fake MPD for testing Hearth: speaks the protocol subset Hearth uses, downloads the stream URL
it's told to play and parses the WAV header, logging everything. Never produces sound.

Playback clock (group sync tests): "playing" starts FAKE_MPD_DELAY_MS after the stream's first
bytes arrive and runs FAKE_MPD_PPM fast; `status` reports `elapsed` from that clock, and the
stream record logs `zero_unix`, the moment position 0 was "heard"."""
import json, os, socket, struct, sys, threading, time, urllib.request
DELAY = float(os.environ.get("FAKE_MPD_DELAY_MS", "700")) / 1000
PPM = float(os.environ.get("FAKE_MPD_PPM", "0"))
# Rebuffer simulation: LOG + ".jump" holds a total of ms the player has fallen behind (it
# paused to rebuffer); each increase pushes the playing stream's zero that much later.
jumped = {"ms": 0.0}
def check_jump():
    try:
        want = float(open(LOG + ".jump").read().strip() or 0)
    except (OSError, ValueError):
        return
    if want != jumped["ms"] and st["streams"] and "zero_unix" in st["streams"][-1]:
        st["streams"][-1]["zero_unix"] += (want - jumped["ms"]) / 1000
        jumped["ms"] = want
PORT = int(sys.argv[2]); LOG = sys.argv[1]
st = {"volume": 40, "state": "stop", "queue": {}, "next": 1, "songid": None, "events": [], "streams": []}
lock = threading.Lock()
_save_lock = threading.Lock()
def log(**e):
    e["t"] = round(time.time(), 3); st["events"].append(e)
    # written whole, then renamed: readers never see half a file; one thread at a time, or one
    # could publish another's half-written temp file
    with _save_lock:
        with open(LOG + ".tmp", "w") as f:
            json.dump({k: v for k, v in st.items() if k != "queue"} | {"queue": list(st["queue"].items())}, f)
        os.replace(LOG + ".tmp", LOG)
cur = {"stop": None}
def pull(url, rec):
    stop = threading.Event()
    if cur["stop"]: cur["stop"].set()
    cur["stop"] = stop
    def run():
        try:
            r = urllib.request.urlopen(url, timeout=10)
            h = r.read(44)
            rec["zero_unix"] = time.time() + DELAY
            rec["status"] = r.status; rec["ctype"] = r.headers.get("content-type"); rec["clen"] = r.headers.get("content-length")
            if h[:4] == b"RIFF":
                ch, rate = struct.unpack("<HI", h[22:28]); bits = struct.unpack("<H", h[34:36])[0]
                rec["fmt"] = [rate, bits, ch]
            n = 0; rest = b""; pos = 0  # pos: whole samples' bytes looked at so far
            while not stop.is_set():
                b = r.read(8192)
                if not b: rec["eof"] = True; break
                n += len(b); rec["bytes"] = n
                bps = rec.get("fmt", [0, 16])[1] // 8
                b = rest + b; usable = len(b) - len(b) % bps; rest = b[usable:]
                if "first_sound_s" not in rec and "fmt" in rec:
                    # where the music starts in the stream (after any leading silence)
                    i = next((i for i in range(0, usable, bps) if abs(int.from_bytes(b[i:i+bps], "little", signed=True)) > (1 << (8 * bps - 13))), None)
                    if i is not None:
                        rate_, bits_, ch_ = rec["fmt"]
                        rec["first_sound_s"] = ((pos + i) // (bps * ch_)) / rate_
                pos += usable
                cp = max((abs(int.from_bytes(b[i:i+bps], "little", signed=True)) for i in range(0, usable, bps)), default=0)
                rec["peak"] = max(rec.get("peak", 0), cp)
                rec.setdefault("_hist", []).append(cp); rec["_hist"] = rec["_hist"][-12:]
                # loudness along the stream's first seconds: (stream second, peak) per read
                secs = (n - len(b)) / max(1, rec.get("fmt", [1])[0] * bps * rec.get("fmt", [0, 0, 2])[2])
                if secs < 12: rec.setdefault("peaks", []).append([round(secs, 3), cp])
                rec["recent"] = max(rec["_hist"])
        except Exception as e:
            rec["error"] = str(e)
        with lock: log(ev="stream_end", url=url, bytes=rec.get("bytes", 0))
    threading.Thread(target=run, daemon=True).start()
def handle(c):
    f = c.makefile("rwb"); f.write(b"OK MPD 0.22.4\n"); f.flush()
    for line in f:
        line = line.decode().strip(); out = []; err = None
        cmd, _, arg = line.partition(" "); arg = arg.strip().strip('"')
        with lock:
            if cmd == "status":
                check_jump()
                out = [f"volume: {st['volume']}", f"state: {st['state']}", f"playlistlength: {len(st['queue'])}"] + ([f"songid: {st['songid']}"] if st["songid"] else [])
                zero = st["streams"][-1].get("zero_unix") if st["streams"] and st["state"] == "play" else None
                if zero:
                    out.append(f"elapsed: {max(0.0, (time.time() - zero) * (1 + PPM * 1e-6)):.3f}")
            elif cmd == "outputs": out = ["outputid: 0", "outputname: FakeDAC", "plugin: null", "outputenabled: 1"]
            elif cmd == "close": return
            elif cmd == "addid":
                i = str(st["next"]); st["next"] += 1; st["queue"][i] = arg; out = [f"Id: {i}"]; log(ev="addid", id=i, url=arg)
            elif cmd == "playid":
                if arg not in st["queue"]: err = "No such song"
                else:
                    st["songid"] = arg; st["state"] = "play"; rec = {"url": st["queue"][arg]}; st["streams"].append(rec); pull(rec["url"], rec); log(ev="playid", id=arg)
            elif cmd == "stop":
                st["state"] = "stop"; cur["stop"] and cur["stop"].set(); log(ev="stop")
            elif cmd == "deleteid":
                if st["queue"].pop(arg, None) is None: err = "No such song"
                else:
                    if st["songid"] == arg: st["songid"] = None; st["state"] = "stop"; cur["stop"] and cur["stop"].set()
                    log(ev="deleteid", id=arg)
            elif cmd == "setvol": st["volume"] = int(arg); log(ev="setvol", v=int(arg))
            else: err = "unknown command"
        f.write(("\n".join(out) + ("\n" if out else "") + (f"ACK [5@0] {{{cmd}}} {err}\n" if err else "OK\n")).encode()); f.flush()
s = socket.socket(); s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1); s.bind(("127.0.0.1", PORT)); s.listen()
log(ev="start")
def dumper():
    while True:
        time.sleep(0.3)
        with lock: log(ev="tick"); st["events"].pop()
threading.Thread(target=dumper, daemon=True).start()
while True:
    c, _ = s.accept(); threading.Thread(target=lambda: (handle(c), c.close()), daemon=True).start()
