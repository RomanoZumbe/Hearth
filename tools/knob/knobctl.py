#!/usr/bin/env python3
"""knobctl: talk to a Hearth knob (CrowPanel 1.46" ESP32-S3) directly over its USB serial port,
without Hearth. Speaks the knob protocol (plugins/knob/firmware/PROTOCOL.md). Standard library
only.

  knobctl.py monitor                 print everything the knob sends (events, logs)
  knobctl.py demo [--secs N]         fake a zone: volume, levels, now playing, a cover; turns
                                     change the volume (acknowledged like Hearth will)
  knobctl.py menu                    show a sample menu, print what is chosen
  knobctl.py snapshot out.png        save what the screen shows
  knobctl.py send '{"t":"settings","rest":"now"}'   send one message
  knobctl.py inject turn 3 | press | long_press | double_press | tap X Y | swipe DIR

--port defaults to /dev/ttyACM0 (or $HEARTH_KNOB).
"""
import argparse, json, math, os, queue, select, struct, sys, termios, threading, time, zlib

VERSION = 1
MSG, BLOB, LOG = 1, 2, 3
BLOB_COVER, BLOB_SNAPSHOT = 1, 2


# ---------------------------------------------------------------- framing (mirrors firmware/main/frame.c)

def crc16(data: bytes) -> int:
    crc = 0xFFFF
    for b in data:
        crc ^= b << 8
        for _ in range(8):
            crc = ((crc << 1) ^ 0x1021) & 0xFFFF if crc & 0x8000 else (crc << 1) & 0xFFFF
    return crc


def cobs_encode(data: bytes) -> bytes:
    out = bytearray([0])
    code_at, code = 0, 1
    for b in data:
        if b == 0:
            out[code_at] = code
            code_at, code = len(out), 1
            out.append(0)
        else:
            out.append(b)
            code += 1
            if code == 0xFF:
                out[code_at] = code
                code_at, code = len(out), 1
                out.append(0)
    out[code_at] = code
    return bytes(out)


def cobs_decode(data: bytes) -> bytes:
    out, i = bytearray(), 0
    while i < len(data):
        code = data[i]
        i += 1
        if code == 0 or i + code - 1 > len(data):
            raise ValueError("bad COBS")
        out += data[i:i + code - 1]
        i += code - 1
        if code != 0xFF and i < len(data):
            out.append(0)
    return bytes(out)


def encode(ftype: int, payload: bytes) -> bytes:
    raw = bytes([VERSION, ftype]) + payload
    raw += struct.pack("<H", crc16(raw))
    return cobs_encode(raw) + b"\x00"


def decode(frame: bytes):
    """One frame without its delimiter → (type, payload), or None when damaged."""
    try:
        raw = cobs_decode(frame)
    except ValueError:
        return None
    if len(raw) < 4 or raw[0] != VERSION or struct.unpack("<H", raw[-2:])[0] != crc16(raw[:-2]):
        return None
    return raw[1], raw[2:-2]


def blob(kind: int, ident: int, offset: int, total: int, data: bytes) -> bytes:
    return struct.pack("<BHII", kind, ident, offset, total) + data


def unblob(payload: bytes):
    kind, ident, offset, total = struct.unpack("<BHII", payload[:11])
    return kind, ident, offset, total, payload[11:]


class Receiver:
    """Feed bytes, get (type, payload) frames; counts damaged ones."""

    def __init__(self):
        self.buf, self.bad = bytearray(), 0

    def feed(self, data: bytes):
        out = []
        for b in data:
            if b:
                self.buf.append(b)
                continue
            if self.buf:
                f = decode(bytes(self.buf))
                if f:
                    out.append(f)
                else:
                    self.bad += 1
            self.buf.clear()
        return out


# ---------------------------------------------------------------- the port

class Knob:
    def __init__(self, port):
        self.fd = os.open(port, os.O_RDWR | os.O_NOCTTY | os.O_NONBLOCK)
        a = termios.tcgetattr(self.fd)
        a[0] = 0                                    # iflag: raw
        a[1] = 0                                    # oflag
        a[2] = termios.CS8 | termios.CREAD | termios.CLOCAL
        a[3] = 0                                    # lflag: no echo, no canonical mode
        a[4] = a[5] = termios.B115200               # ignored by USB CDC, kept sane
        a[6][termios.VMIN], a[6][termios.VTIME] = 0, 0
        termios.tcsetattr(self.fd, termios.TCSANOW, a)
        self.rx, self.events, self.logs = Receiver(), queue.Queue(), []
        self.blobs = {}
        self.alive = True
        self.lock = threading.Lock()
        threading.Thread(target=self._read, daemon=True).start()

    def _read(self):
        while self.alive:
            r, _, _ = select.select([self.fd], [], [], 0.2)
            if not r:
                continue
            try:
                data = os.read(self.fd, 65536)
            except (BlockingIOError, InterruptedError):
                continue
            except OSError:
                break
            for ftype, payload in self.rx.feed(data):
                if ftype == MSG:
                    try:
                        self.events.put(json.loads(payload.decode("utf-8")))
                    except ValueError:
                        pass
                elif ftype == LOG:
                    line = payload.decode("utf-8", "replace")
                    self.logs.append(line)
                    self.events.put({"t": "_log", "text": line})
                elif ftype == BLOB:
                    kind, ident, offset, total, data = unblob(payload)
                    b = self.blobs.setdefault((kind, ident), bytearray(total))
                    b[offset:offset + len(data)] = data

    def _write(self, data: bytes):
        with self.lock:
            view = memoryview(data)
            while view:
                try:
                    n = os.write(self.fd, view)
                    view = view[n:]
                except BlockingIOError:
                    select.select([], [self.fd], [], 0.5)

    def send(self, msg: dict):
        self._write(encode(MSG, json.dumps(msg, separators=(",", ":"), ensure_ascii=False).encode("utf-8")))

    def send_cover(self, ident: int, w: int, h: int, rgb565: bytes, chunk=4000):
        self.send({"t": "cover", "id": ident, "w": w, "h": h, "fmt": "rgb565le"})
        for off in range(0, len(rgb565), chunk):
            self._write(encode(BLOB, blob(BLOB_COVER, ident, off, len(rgb565), rgb565[off:off + chunk])))

    def wait(self, pred, timeout=3.0):
        """Next event matching pred (or None)."""
        end = time.time() + timeout
        while time.time() < end:
            try:
                ev = self.events.get(timeout=max(0.01, end - time.time()))
            except queue.Empty:
                break
            if pred(ev):
                return ev
        return None

    def hello(self, timeout=6.0):
        self.send({"t": "hello"})
        return self.wait(lambda e: e.get("t") == "hello", timeout)

    def snapshot(self, timeout=15.0):
        """The screen as (w, h, rgb565 little-endian bytes)."""
        self.send({"t": "snapshot"})
        head = self.wait(lambda e: e.get("t") == "snapshot", timeout)
        if not head or "error" in head:
            raise RuntimeError(f"no snapshot: {head}")
        if not self.wait(lambda e: e.get("t") == "snapshot_end" and e.get("id") == head["id"], timeout):
            raise RuntimeError("snapshot incomplete")
        return head["w"], head["h"], bytes(self.blobs.pop((BLOB_SNAPSHOT, head["id"])))

    def close(self):
        self.alive = False
        os.close(self.fd)


# ---------------------------------------------------------------- images

def rgb565_to_png(w, h, data: bytes) -> bytes:
    rows = bytearray()
    for y in range(h):
        rows.append(0)
        for x in range(w):
            v = data[(y * w + x) * 2] | (data[(y * w + x) * 2 + 1] << 8)
            r, g, b = (v >> 11) & 0x1F, (v >> 5) & 0x3F, v & 0x1F
            rows += bytes(((r * 527 + 23) >> 6, (g * 259 + 33) >> 6, (b * 527 + 23) >> 6))
    def chunk(tag, body):
        return struct.pack(">I", len(body)) + tag + body + struct.pack(">I", zlib.crc32(tag + body) & 0xFFFFFFFF)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0)) + chunk(b"IDAT", zlib.compress(bytes(rows), 6)) + chunk(b"IEND", b"")


def demo_cover(size=150, hue=0.0) -> bytes:
    """A generated cover: a warm gradient with rings, RGB565 little-endian."""
    out = bytearray()
    c = size / 2
    for y in range(size):
        for x in range(size):
            d = math.hypot(x - c, y - c) / c
            t = (x + y) / (2 * size)
            r = int(255 * (0.55 + 0.45 * math.sin(6.28 * (hue + t))) * (0.6 + 0.4 * (math.sin(d * 18) > 0)))
            g = int(140 * (0.5 + 0.5 * math.sin(6.28 * (hue + t + 0.33))))
            b = int(200 * (0.5 + 0.5 * math.sin(6.28 * (hue + t + 0.66))))
            v = ((r >> 3) << 11) | ((g >> 2) << 5) | (b >> 3)
            out += struct.pack("<H", v)
    return bytes(out)


# ---------------------------------------------------------------- commands

def print_event(ev):
    if ev.get("t") == "_log":
        print(f"  log: {ev['text']}")
    else:
        print(json.dumps(ev, ensure_ascii=False))


def cmd_monitor(k, a):
    k.hello()
    while True:
        ev = k.wait(lambda e: True, 3600)
        if ev:
            print_event(ev)


DEMO_TRACKS = [
    ("Hisingen Blues", "Graveyard", "Hisingen Blues", 245_000),
    ("Mörk Gryning", "Ensamhetens Död", "Själens Sånger", 312_000),
    ("Uncomfortably Numb", "Graveyard", "Hisingen Blues", 288_000),
]


def cmd_demo(k, a):
    h = k.hello()
    print("knob:", h)
    k.send({"t": "settings", "rest": a.rest, "led": a.led, "brightness": 70, "idle_s": 0})
    vol, track, t0 = 35, 0, time.time()
    title, artist, album, length = DEMO_TRACKS[track]
    k.send({"t": "state", "zone": "Wohnzimmer", "volume": vol, "muted": False, "playing": True, "title": title,
            "artist": artist, "album": album, "pos_ms": 0, "len_ms": length, "mode": "normal"})
    k.send_cover(1, 150, 150, demo_cover())
    end = time.time() + a.secs
    next_levels = 0.0
    while time.time() < end:
        now = time.time()
        if now >= next_levels:
            ph = now - t0
            env = 0.5 + 0.5 * math.sin(ph * 1.7)
            l = -38 + 30 * env + 4 * math.sin(ph * 13)
            r = -40 + 30 * (0.5 + 0.5 * math.sin(ph * 1.7 + 0.6)) + 4 * math.sin(ph * 11)
            k.send({"t": "levels", "l": [round(l, 1), round(min(0, l + 7), 1)], "r": [round(r, 1), round(min(0, r + 7), 1)]})
            next_levels = now + 1 / 30
        ev = k.wait(lambda e: True, 0.01)
        if not ev:
            continue
        print_event(ev)
        if ev.get("t") == "turn":
            step = 1 if ev.get("speed", 0) < 8 else 3
            vol = max(0, min(100, vol + ev["steps"] * step))
            k.send({"t": "state", "volume": vol, "ack": ev["seq"]})
        elif ev.get("t") == "press":
            track = (track + 1) % len(DEMO_TRACKS)
            title, artist, album, length = DEMO_TRACKS[track]
            k.send({"t": "state", "title": title, "artist": artist, "album": album, "pos_ms": 0, "len_ms": length})
            k.send_cover(track + 1, 150, 150, demo_cover(hue=track * 0.3))
        elif ev.get("t") == "double_press":
            k.send({"t": "state", "muted": True})


SAMPLE_MENU = {"t": "menu", "title": "Hearth", "sel": 0, "items": [
    {"id": "zone", "label": "Zone: Wohnzimmer", "icon": "zone"},
    {"id": "play", "label": "Play / pause", "icon": "play"},
    {"id": "next", "label": "Next track", "icon": "next"},
    {"id": "fav", "label": "Favourites", "icon": "star"},
    {"id": "playlists", "label": "Playlists", "icon": "playlist"},
    {"id": "radio", "label": "Radio", "icon": "radio"},
    {"id": "inputs", "label": "Inputs", "icon": "input"},
    {"id": "kiosk", "label": "Drive the screen", "icon": "screen"},
    {"id": "settings", "label": "Settings", "icon": "settings"},
]}


def cmd_menu(k, a):
    k.hello()
    k.send({"t": "state", "zone": "Wohnzimmer", "volume": 30, "playing": False})
    k.send(SAMPLE_MENU)
    print("menu shown: turn to scroll, press to choose, long press to go back (ctrl-c to stop)")
    while True:
        ev = k.wait(lambda e: e.get("t") != "_log", 3600)
        if ev:
            print_event(ev)
            if ev.get("t") == "menu_back":
                k.send({"t": "menu", "close": True})


def cmd_snapshot(k, a):
    k.hello()
    w, h, data = k.snapshot()
    with open(a.out, "wb") as f:
        f.write(rgb565_to_png(w, h, data))
    print(f"{a.out}: {w}x{h}")


def cmd_send(k, a):
    k.hello()
    k.send(json.loads(a.json))
    ev = k.wait(lambda e: e.get("t") != "_log", 1.0)
    if ev:
        print_event(ev)


def cmd_inject(k, a):
    k.hello()
    msg = {"t": "inject", "ev": a.ev}
    if a.ev == "turn":
        msg["steps"] = int(a.args[0]) if a.args else 1
    elif a.ev == "tap":
        msg["x"], msg["y"] = int(a.args[0]), int(a.args[1])
    elif a.ev == "swipe":
        msg["dir"] = a.args[0] if a.args else "left"
    k.send(msg)
    ev = k.wait(lambda e: e.get("t") not in ("_log",), 1.0)
    if ev:
        print_event(ev)


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--port", default=os.environ.get("HEARTH_KNOB", "/dev/ttyACM0"))
    sub = p.add_subparsers(dest="cmd", required=True)
    sub.add_parser("monitor")
    d = sub.add_parser("demo")
    d.add_argument("--secs", type=float, default=3600)
    d.add_argument("--rest", default="vu", choices=["vu", "now", "volume"])
    d.add_argument("--led", default="vu", choices=["off", "accent", "volume", "vu"])
    sub.add_parser("menu")
    s = sub.add_parser("snapshot")
    s.add_argument("out")
    se = sub.add_parser("send")
    se.add_argument("json")
    i = sub.add_parser("inject")
    i.add_argument("ev", choices=["turn", "press", "long_press", "double_press", "tap", "swipe"])
    i.add_argument("args", nargs="*")
    a = p.parse_args()
    k = Knob(a.port)
    try:
        {"monitor": cmd_monitor, "demo": cmd_demo, "menu": cmd_menu, "snapshot": cmd_snapshot, "send": cmd_send,
         "inject": cmd_inject}[a.cmd](k, a)
    except KeyboardInterrupt:
        pass
    finally:
        k.close()


if __name__ == "__main__":
    main()
