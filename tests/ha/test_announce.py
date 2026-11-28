"""Phase 4: announcements from Home Assistant. A speaker says it can announce, and
`play_media` with `announce: true` (what `tts.speak` and announce automations send) plays it on
top of the zone's music in Hearth, which then goes on. Against a test server without users
(silent virtual outputs)."""

from __future__ import annotations

import http.server
import math
import struct
import threading

from homeassistant.components.media_player import (
    ATTR_MEDIA_ANNOUNCE,
    ATTR_MEDIA_CONTENT_ID,
    ATTR_MEDIA_CONTENT_TYPE,
    ATTR_MEDIA_EXTRA,
    DOMAIN as MP,
    MediaPlayerEntityFeature,
)
from homeassistant.const import ATTR_ENTITY_ID, ATTR_SUPPORTED_FEATURES
from homeassistant.core import HomeAssistant
from homeassistant.helpers import entity_registry as er

from custom_components.hearth.const import DOMAIN
from helpers import hearth, quiet, server_id, setup_entry, until


def tone(seconds: float = 1.2, rate: int = 16000) -> bytes:
    n = int(seconds * rate)
    data = b"".join(struct.pack("<h", int(0.4 * 32767 * math.sin(2 * math.pi * 700 * i / rate))) for i in range(n))
    return b"RIFF" + struct.pack("<I", 36 + len(data)) + b"WAVEfmt " + struct.pack("<IHHIIHH", 16, 1, 1, rate, rate * 2, 2, 16) + b"data" + struct.pack("<I", len(data)) + data


class _Files(http.server.BaseHTTPRequestHandler):
    body = tone()

    def log_message(self, *a):
        pass

    def do_GET(self):
        self.send_response(200)
        self.send_header("content-type", "audio/wav")
        self.send_header("content-length", str(len(self.body)))
        self.end_headers()
        self.wfile.write(self.body)


async def test_announce(hass: HomeAssistant) -> None:
    srv = http.server.ThreadingHTTPServer(("127.0.0.1", 0), _Files)
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    url = f"http://127.0.0.1:{srv.server_address[1]}/tts_proxy/hello.wav"
    try:
        await quiet(hass)
        await setup_entry(hass)
        outs = sorted([o for o in (await hearth(hass, "/api/outputs"))[1] if o["kind"] == "null"], key=lambda o: o["name"])
        sid = await server_id(hass)
        ent = er.async_get(hass).async_get_entity_id(MP, DOMAIN, f"{sid}-{outs[0]['id']}")
        state = hass.states.get(ent)
        assert state.attributes[ATTR_SUPPORTED_FEATURES] & MediaPlayerEntityFeature.MEDIA_ANNOUNCE

        def zone() -> dict:
            return next(z for z in hearth_zones if any(o["id"] == outs[0]["id"] for o in z["outputs"]))

        async def announcing() -> dict | None:
            nonlocal hearth_zones
            hearth_zones = (await hearth(hass, "/api/zones"))[1]
            return zone().get("announcing")

        hearth_zones: list = []
        # an idle speaker: the announcement plays alone, the queue stays as it was
        await hass.services.async_call(
            MP, "play_media",
            {ATTR_ENTITY_ID: ent, ATTR_MEDIA_CONTENT_ID: url, ATTR_MEDIA_CONTENT_TYPE: "music", ATTR_MEDIA_ANNOUNCE: True, ATTR_MEDIA_EXTRA: {"volume": 0.3}},
            blocking=True,
        )
        info = await until(announcing, 3)
        assert info and info["mode"] == "duck"
        assert await until(lambda: _not(announcing()), 8)
        assert zone()["queue"] == []

        # while music plays: on top of it, and the music goes on
        album = next(a for a in (await hearth(hass, "/api/albums"))[1] if a["title"] == "Long Tones")
        await hearth(hass, f"/api/zones/{zone()['id']}/queue", "POST", {"album_id": album["id"], "mode": "replace"})
        await until(lambda: _playing(hass, outs[0]["id"]), 8)
        await hass.services.async_call(
            MP, "play_media",
            {ATTR_ENTITY_ID: ent, ATTR_MEDIA_CONTENT_ID: url, ATTR_MEDIA_CONTENT_TYPE: "music", ATTR_MEDIA_ANNOUNCE: True},
            blocking=True,
        )
        assert await until(announcing, 3)
        assert await until(lambda: _not(announcing()), 8)
        hearth_zones = (await hearth(hass, "/api/zones"))[1]
        assert zone()["state"] == "playing" and zone()["now_playing"]["title"] == "Tone 1"
        await hearth(hass, f"/api/zones/{zone()['id']}/control", "POST", {"action": "stop"})
    finally:
        srv.shutdown()


async def _not(coro) -> bool:
    return not await coro


async def _playing(hass: HomeAssistant, output_id: str) -> bool:
    zones = (await hearth(hass, "/api/zones"))[1]
    return any(z["state"] == "playing" for z in zones if any(o["id"] == output_id for o in z["outputs"]))
