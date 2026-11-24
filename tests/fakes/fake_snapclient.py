"""A fake Snapcast client for tests (import it; it plays nothing).

Written from the Snapcast protocol description (doc/binary_protocol.md), like Hearth's server
side. Sends Hello, records Server Settings, Codec Headers and Wire Chunks, and runs time sync
with Time messages. Its clock is the monotonic clock shifted by `clock_offset_s`, so the
server's clock offset has to be worked out from Time messages, as a real client does.
"""
import json, socket, statistics, struct, threading, time

HDR = struct.Struct("<HHHiiiiI")  # type, id, refersTo, sent sec/usec, received sec/usec, size
CODEC_HEADER, WIRE_CHUNK, SERVER_SETTINGS, TIME, HELLO, CLIENT_INFO, ERROR = 1, 2, 3, 4, 5, 7, 8


def tv(ns):
    us = ns // 1000
    return us // 1_000_000, us % 1_000_000


def ns(sec, usec):
    return (sec * 1_000_000 + usec) * 1000


def recv_exact(sock, n):
    b = b""
    while len(b) < n:
        c = sock.recv(n - len(b))
        if not c:
            raise EOFError
        b += c
    return b


def lp(p, at=0):
    """A u32-length-prefixed field at `at`: (bytes, next offset)."""
    (n,) = struct.unpack_from("<I", p, at)
    return p[at + 4:at + 4 + n], at + 4 + n


class FakeSnapClient:
    def __init__(self, port, id="00:11:22:33:44:55", host="kitchen-pi", instance=1, clock_offset_s=12345.678, version="0.0-test", time_sync=True):
        self.offset_ns = int(clock_offset_s * 1e9)
        self.settings, self.codecs, self.chunks, self.diffs, self.errors = [], [], [], [], []
        self.lock = threading.Lock()
        self.ids = 0
        self.sock = socket.create_connection(("127.0.0.1", port))
        self.alive = True
        hello = {"Arch": "x86_64", "ClientName": "Snapclient", "HostName": host, "ID": id, "Instance": instance,
                 "MAC": id, "OS": "test", "SnapStreamProtocolVersion": 2, "Version": version}
        self.send(HELLO, self.json(hello))
        self.hello_id = self.ids
        self.settings_refers = []  # refersTo of each Server Settings
        threading.Thread(target=self.read, daemon=True).start()
        if time_sync:
            threading.Thread(target=self.sync, daemon=True).start()

    def now(self):
        return time.monotonic_ns() + self.offset_ns

    @staticmethod
    def json(v):
        b = json.dumps(v).encode()
        return struct.pack("<I", len(b)) + b

    def send(self, typ, payload=b"", refers_to=0):
        with self.lock:
            self.ids = (self.ids + 1) % 65536
            s, u = tv(self.now())
            self.sock.sendall(HDR.pack(typ, self.ids, refers_to, s, u, 0, 0, len(payload)) + payload)

    def client_info(self, volume, muted):
        self.send(CLIENT_INFO, self.json({"volume": volume, "muted": muted}))

    def sync(self):
        while self.alive:
            try:
                self.send(TIME, struct.pack("<ii", 0, 0))
            except OSError:
                return
            time.sleep(0.2)

    def read(self):
        try:
            while True:
                h = HDR.unpack(recv_exact(self.sock, HDR.size))
                received = self.now()
                typ, _, refers, ss, su, _, _, size = h
                p = recv_exact(self.sock, size) if size else b""
                if typ == SERVER_SETTINGS:
                    self.settings.append(json.loads(lp(p)[0]))
                    self.settings_refers.append(refers)
                elif typ == CODEC_HEADER:
                    codec, at = lp(p)
                    header, _ = lp(p, at)
                    self.codecs.append((codec.decode(), header, len(self.chunks)))
                elif typ == WIRE_CHUNK:
                    s, u = struct.unpack_from("<ii", p)
                    data, _ = lp(p, 8)
                    self.chunks.append((ns(s, u), data))
                elif typ == TIME:
                    # latency_c2s (from the reply) and latency_s2c (from its header): half
                    # their difference is the server's clock minus ours.
                    c2s = ns(*struct.unpack_from("<ii", p))
                    s2c = received - ns(ss, su)
                    self.diffs.append((c2s - s2c) // 2)
                elif typ == ERROR:
                    self.errors.append(p)
        except (EOFError, OSError):
            pass
        self.alive = False

    # ---- what the tests look at

    def server_offset(self):
        """Server clock minus this client's clock (median of the Time exchanges)."""
        return statistics.median(self.diffs[-20:]) if self.diffs else None

    def buffer_ns(self):
        return self.settings[-1]["bufferMs"] * 1_000_000 if self.settings else 0

    def play_times(self, first=0):
        """(play time in server ns, s16 samples) for each chunk from index `first`."""
        b = self.buffer_ns()
        return [(t + b, struct.unpack(f"<{len(d) // 2}h", d)) for t, d in self.chunks[first:]]

    def close(self):
        self.alive = False
        try:
            self.sock.shutdown(socket.SHUT_RDWR)
        except OSError:
            pass
        try:
            self.sock.close()
        except OSError:
            pass
