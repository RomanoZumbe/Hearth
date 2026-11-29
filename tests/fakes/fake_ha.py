"""Fake Home Assistant for testing Hearth's HA outputs (Home Assistant plan, phase 5): the REST
API (/api/config, /api/services/media_player/*) and the WebSocket API (/api/websocket: auth,
config/entity_registry/list, subscribe_entities, get_config, ping), on one port. Never plays a
sound: a player told to play_media fetches the stream and only counts what arrives.

Players: media_player.kitchen_echo (alexa_media), media_player.living_sonos (sonos) and
media_player.hearth_den (Hearth's own integration, which Hearth must never offer).
Test controls: GET /control/takeover?entity=… (another app plays something else on it),
GET /control/volume?entity=…&level=0.3 (the volume changed in HA), GET /control/off?entity=….
argv: state file (JSON: calls, players, stream stats), port (default 18700)."""
import asyncio, base64, hashlib, json, os, struct, sys, threading, time, urllib.parse, urllib.request

STATE = sys.argv[1]
PORT = int(sys.argv[2]) if len(sys.argv) > 2 else 18700
TOKEN = "test-ha-token"
GUID = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11"

players = {
    "media_player.kitchen_echo": {"platform": "alexa_media", "s": "idle", "a": {"friendly_name": "Kitchen Echo", "volume_level": 0.4, "is_volume_muted": False}},
    "media_player.living_sonos": {"platform": "sonos", "s": "idle", "a": {"friendly_name": "Living Room Sonos", "volume_level": 0.2, "is_volume_muted": False}},
    "media_player.hearth_den": {"platform": "hearth", "s": "idle", "a": {"friendly_name": "Den (Hearth)", "volume_level": 0.5, "is_volume_muted": False}},
}
state = {"calls": [], "streams": {}, "auth_ok": 0, "auth_bad": 0}
subscribers = []  # (writer, sub id)
loop = None


_save_lock = threading.Lock()

def save():
    # one thread at a time: else one could publish another's half-written temp file
    with _save_lock:
        tmp = STATE + ".tmp"
        with open(tmp, "w") as f:
            json.dump({**state, "players": {k: {"s": v["s"], **v["a"]} for k, v in players.items()}}, f)
        os.replace(tmp, STATE)


def frame(text):
    b = text.encode()
    n = len(b)
    if n < 126:
        head = struct.pack("!BB", 0x81, n)
    elif n < 65536:
        head = struct.pack("!BBH", 0x81, 126, n)
    else:
        head = struct.pack("!BBQ", 0x81, 127, n)
    return head + b


async def read_frame(reader):
    h = await reader.readexactly(2)
    op, n = h[0] & 0x0F, h[1] & 0x7F
    if n == 126:
        n = struct.unpack("!H", await reader.readexactly(2))[0]
    elif n == 127:
        n = struct.unpack("!Q", await reader.readexactly(8))[0]
    mask = await reader.readexactly(4) if h[1] & 0x80 else b"\0\0\0\0"
    data = bytearray(await reader.readexactly(n))
    for i in range(n):
        data[i] ^= mask[i % 4]
    return op, bytes(data)


def push_change(entity, plus):
    """Tell every subscriber that an entity changed (subscribe_entities' "c")."""
    for w, sid in list(subscribers):
        try:
            w.write(frame(json.dumps({"id": sid, "type": "event", "event": {"c": {entity: {"+": plus}}}})))
        except Exception:
            pass


def change(entity, s=None, **attrs):
    p = players[entity]
    plus = {}
    if s is not None:
        p["s"] = s
        plus["s"] = s
    if attrs:
        p["a"].update(attrs)
        plus["a"] = attrs
    save()
    if loop:
        loop.call_soon_threadsafe(push_change, entity, plus)


def pull(entity, url):
    """Fetch the stream like a player would, counting bytes (and whether it isn't silence)."""
    def run():
        st = state["streams"].setdefault(entity, {})
        st.update(url=url, bytes=0, peak=0, opened=False)
        try:
            with urllib.request.urlopen(url, timeout=10) as r:
                hdr = r.read(44)
                st.update(opened=True, riff=hdr[:4].decode(errors="replace"), rate=struct.unpack("<I", hdr[24:28])[0], bits=struct.unpack("<H", hdr[34:36])[0])
                t0 = time.time()
                change(entity, s="playing", media_content_id=url, media_position=0.0, media_position_updated_at=time.strftime("%Y-%m-%dT%H:%M:%S+00:00", time.gmtime()))
                while time.time() - t0 < 30 and players[entity]["a"].get("media_content_id") == url and players[entity]["s"] == "playing":
                    b = r.read(8192)
                    if not b:
                        break
                    st["bytes"] += len(b)
                    for i in range(0, min(len(b), 1024) - 1, 2):
                        st["peak"] = max(st["peak"], abs(struct.unpack_from("<h", b, i)[0]))
                    save()
        except Exception as e:
            st["error"] = str(e)
        save()
    threading.Thread(target=run, daemon=True).start()


def service(svc, body):
    entity = body.get("entity_id")
    state["calls"].append({"service": svc, **body})
    save()
    if entity not in players:
        return 400
    if svc == "play_media":
        pull(entity, body["media_content_id"])
    elif svc == "media_stop":
        change(entity, s="idle")
    elif svc == "volume_set":
        change(entity, volume_level=body["volume_level"])
    elif svc == "volume_mute":
        change(entity, is_volume_muted=body["is_volume_muted"])
    return 200


async def ws_session(reader, writer):
    writer.write(frame(json.dumps({"type": "auth_required", "ha_version": "2026.11.0"})))
    op, data = await read_frame(reader)
    msg = json.loads(data)
    if msg.get("type") != "auth" or msg.get("access_token") != TOKEN:
        state["auth_bad"] += 1
        save()
        writer.write(frame(json.dumps({"type": "auth_invalid", "message": "Invalid access token"})))
        await writer.drain()
        return
    state["auth_ok"] += 1
    save()
    writer.write(frame(json.dumps({"type": "auth_ok", "ha_version": "2026.11.0"})))
    try:
        while True:
            op, data = await read_frame(reader)
            if op == 8:
                return
            if op != 1:
                continue
            m = json.loads(data)
            t, mid = m.get("type"), m.get("id")
            if t == "config/entity_registry/list":
                res = [{"entity_id": k, "platform": v["platform"]} for k, v in players.items()]
                writer.write(frame(json.dumps({"id": mid, "type": "result", "success": True, "result": res})))
            elif t == "subscribe_entities":
                writer.write(frame(json.dumps({"id": mid, "type": "result", "success": True, "result": None})))
                writer.write(frame(json.dumps({"id": mid, "type": "event", "event": {"a": {k: {"s": v["s"], "a": v["a"]} for k, v in players.items()}}})))
                subscribers.append((writer, mid))
            elif t == "get_config":
                writer.write(frame(json.dumps({"id": mid, "type": "result", "success": True, "result": {"location_name": "Test Home", "version": "2026.11.0"}})))
            elif t == "ping":
                writer.write(frame(json.dumps({"id": mid, "type": "pong"})))
            await writer.drain()
    finally:
        subscribers[:] = [(w, s) for w, s in subscribers if w is not writer]


async def handle(reader, writer):
    try:
        line = (await reader.readline()).decode()
        if not line:
            return
        method, path, _ = line.split(" ", 2)
        headers = {}
        while True:
            h = (await reader.readline()).decode().strip()
            if not h:
                break
            k, v = h.split(":", 1)
            headers[k.strip().lower()] = v.strip()
        body = await reader.readexactly(int(headers.get("content-length", 0))) if headers.get("content-length") else b""
        u = urllib.parse.urlparse(path)
        q = dict(urllib.parse.parse_qsl(u.query))
        if u.path == "/api/websocket" and headers.get("upgrade", "").lower() == "websocket":
            accept = base64.b64encode(hashlib.sha1((headers["sec-websocket-key"] + GUID).encode()).digest()).decode()
            writer.write(f"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n".encode())
            await writer.drain()
            await ws_session(reader, writer)
            return
        status, out = 404, {"message": "not found"}
        if u.path.startswith("/control/"):
            e = q.get("entity", "media_player.kitchen_echo")
            if u.path == "/control/takeover":
                change(e, s="playing", media_content_id="spotify:track:other-app")
            elif u.path == "/control/volume":
                change(e, volume_level=float(q["level"]))
            elif u.path == "/control/off":
                change(e, s="off")
            status, out = 200, {"ok": True}
        elif u.path.startswith("/api/"):
            if headers.get("authorization") != f"Bearer {TOKEN}":
                status, out = 401, {"message": "Unauthorized"}
            elif u.path == "/api/config":
                status, out = 200, {"version": "2026.11.0", "location_name": "Test Home"}
            elif u.path.startswith("/api/services/media_player/") and method == "POST":
                status = service(u.path.rsplit("/", 1)[1], json.loads(body or b"{}"))
                out = []
        b = json.dumps(out).encode()
        writer.write(f"HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {len(b)}\r\nConnection: close\r\n\r\n".encode() + b)
        await writer.drain()
    except (asyncio.IncompleteReadError, ConnectionError):
        pass
    finally:
        try:
            writer.close()
        except Exception:
            pass


async def main():
    global loop
    loop = asyncio.get_running_loop()
    save()
    srv = await asyncio.start_server(handle, "127.0.0.1", PORT)
    async with srv:
        await srv.serve_forever()


asyncio.run(main())
