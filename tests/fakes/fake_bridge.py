"""A fake Hearth bridge speaking HEP, for tests (import it; it plays nothing).

Control connection with time sync and a device list; follows the server's BridgeConfig by
opening a connection per enabled card (and reopening it when the server closes it while the
card is still on); records every card's Configure and audio; answers InputStart by sending the
virtual-input test pattern ((n % 251) - 125 in 24-bit steps) as s24, or s16 for system sound.
"""
import json, socket, struct, threading, time


def frame(ty, payload=b""):
    return struct.pack("<IB", len(payload) + 1, ty) + payload


def recv_exact(sock, n):
    b = b""
    while len(b) < n:
        c = sock.recv(n - len(b))
        if not c:
            raise EOFError
        b += c
    return b


def read_frame(sock):
    (n,) = struct.unpack("<I", recv_exact(sock, 4))
    body = recv_exact(sock, n)
    return body[0], body[1:]


def pattern(n):
    return (n % 251) - 125


class Card:
    """One sound card's connection."""
    def __init__(self, bridge, dev, fmt):
        self.bridge, self.dev, self.fmt = bridge, dev, fmt
        self.configs, self.types, self.samples = [], [], []
        self.chunks = []  # s16 audio: (play_at, samples)
        self.arrivals = []  # monotonic ns when each of those chunks arrived
        self.closed_by_server = False
        self.sock = socket.create_connection(bridge.addr)
        hello = {"protocol": 1, "id": f"{bridge.id}/{dev}", "name": dev, "version": "test", "parent": bridge.id, "device": dev, "max_rate": 192000, "key": bridge.key}
        if fmt:
            hello["format"] = fmt
        self.sock.sendall(frame(1, json.dumps(hello).encode()))
        self.alive = True
        threading.Thread(target=self.read, daemon=True).start()
        threading.Thread(target=self.ping, daemon=True).start()

    def ping(self):
        while self.alive:
            try:
                self.sock.sendall(frame(8))
            except OSError:
                return
            time.sleep(2)

    def read(self):
        try:
            while True:
                ty, p = read_frame(self.sock)
                if ty == 2:
                    self.bridge.log.append(("card_welcome", self.dev))
                elif ty == 5:
                    self.configs.append(struct.unpack("<IH", p[:6]))
                elif ty in (6, 12, 13, 14):
                    self.types.append(ty)
                    if ty == 12:
                        (play_at,) = struct.unpack_from("<q", p)
                        d = p[8:]
                        self.chunks.append((play_at, struct.unpack(f"<{len(d) // 2}h", d)))
                        self.arrivals.append(time.monotonic_ns())
                    if ty == 13:
                        d = p[8:]
                        self.samples.extend(int.from_bytes(d[i:i + 3], "little", signed=True) for i in range(0, len(d) - 2, 3))
        except (EOFError, OSError):
            pass
        self.alive = False
        if not self.bridge.closing:
            self.closed_by_server = True
            self.bridge.card_closed(self)

    def close(self):
        self.alive = False
        try:
            self.sock.close()
        except OSError:
            pass


class FakeBridge:
    def __init__(self, port, id="kitchen", name="Kitchen", outputs=(), inputs=(), key=None, host=None, features=(), arch=None, version="test-bridge"):
        self.addr = ("127.0.0.1", port)
        self.id, self.name, self.key = id, name, key
        self.outputs, self.inputs = list(outputs), list(inputs)
        self.cards, self.configs, self.log = {}, [], []
        self.offset = 0
        self.sending = {}
        self.closing = False
        self.lock = threading.Lock()
        self.sock = socket.create_connection(self.addr)
        hello = {"protocol": 1, "id": id, "name": name, "version": version, "kind": "bridge", "playback": False, "key": key}
        if host:
            hello["host"] = host
        if features:
            hello["features"] = list(features)
        if arch:
            hello["arch"] = arch
        self.send(1, json.dumps(hello).encode())
        self.connected = threading.Event()
        self.ended = threading.Event()
        threading.Thread(target=self.read, daemon=True).start()
        threading.Thread(target=self.sync, daemon=True).start()

    def send(self, ty, payload=b""):
        with self.lock:
            self.sock.sendall(frame(ty, payload))

    def devices(self):
        return {"outputs": self.outputs, "inputs": self.inputs}

    def set_devices(self, outputs=None, inputs=None):
        if outputs is not None:
            self.outputs = outputs
        if inputs is not None:
            self.inputs = inputs
        self.send(16, json.dumps(self.devices()).encode())

    def sync(self):
        while not self.ended.is_set():
            try:
                self.send(3, struct.pack("<q", time.monotonic_ns()))
            except OSError:
                return
            time.sleep(0.5)

    def read(self):
        try:
            while True:
                ty, p = read_frame(self.sock)
                if ty == 2:
                    self.connected.set()
                    self.send(16, json.dumps(self.devices()).encode())
                elif ty == 4:
                    t1, t2, t3 = struct.unpack("<qqq", p[:24])
                    t4 = time.monotonic_ns()
                    self.offset = ((t2 - t1) + (t3 - t4)) // 2
                elif ty == 17:
                    cfg = json.loads(p)
                    self.configs.append(cfg)
                    self.apply(cfg)
                elif ty == 18:
                    st = json.loads(p)
                    self.log.append(("input_start", st))
                    self.start_input(st)
                elif ty == 19:
                    dev = json.loads(p)["dev"]
                    self.log.append(("input_stop", dev))
                    self.sending.pop(dev, None)
                elif ty == 22:
                    self.log.append(("kiosk", json.loads(p)))
                elif ty == 23:
                    self.log.append(("power", json.loads(p)))
                elif ty == 24:
                    self.log.append(("activity", json.loads(p)))
                elif ty == 25:
                    self.log.append(("update", json.loads(p)))
        except (EOFError, OSError):
            pass
        self.ended.set()

    def apply(self, cfg):
        for dev, c in cfg.get("outputs", {}).items():
            card = self.cards.get(dev)
            if c["enabled"] and (card is None or not card.alive or card.fmt != c.get("format")):
                if card:
                    card.close()
                self.cards[dev] = Card(self, dev, c.get("format"))
            elif not c["enabled"] and card:
                card.close()
                del self.cards[dev]

    def card_closed(self, card):
        """The server closed a card (renamed, format changed): reopen it if it's still on."""
        def reopen():
            time.sleep(0.3)
            cfg = self.configs[-1] if self.configs else {}
            c = cfg.get("outputs", {}).get(card.dev)
            if c and c["enabled"] and self.cards.get(card.dev) is card and not self.closing:
                self.cards[card.dev] = Card(self, card.dev, c.get("format"))
        threading.Thread(target=reopen, daemon=True).start()

    def start_input(self, st):
        dev = st["dev"]
        idx = next(i for i, d in enumerate(self.inputs) if d["dev"] == dev)
        token = object()
        self.sending[dev] = token
        rate, ch = st["rate"], st["channels"]
        system = st["format"] == "s16"

        def run():
            n = 0
            per = rate // 50 * ch  # 20 ms
            start = time.monotonic()
            k = 0
            while self.sending.get(dev) is token and not self.ended.is_set():
                k += 1
                vals = [pattern(n + i) for i in range(per)]
                n += per
                if system:
                    data, code = b"".join(struct.pack("<h", v) for v in vals), 1
                else:
                    data, code = b"".join(v.to_bytes(3, "little", signed=True) for v in vals), 2
                at = time.monotonic_ns() + self.offset
                try:
                    self.send(20, struct.pack("<HBq", idx, code, at) + data)
                except OSError:
                    return
                time.sleep(max(0, start + k * 0.02 - time.monotonic()))
        threading.Thread(target=run, daemon=True).start()

    def raw(self, ty, payload=b""):
        self.send(ty, payload)

    def close(self):
        self.closing = True
        for c in list(self.cards.values()):
            c.close()
        try:
            self.sock.close()
        except OSError:
            pass
