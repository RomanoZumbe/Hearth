"""Phase 2: the integration set up against a test Hearth server without users (two silent
virtual outputs): setup by hand and by discovery, a media player per speaker, what they show,
the controls, grouping, sources, track events, and reconnecting."""

from __future__ import annotations

import http.server
import threading
from ipaddress import ip_address

from homeassistant import config_entries
from homeassistant.components.media_player import (
    ATTR_GROUP_MEMBERS,
    ATTR_INPUT_SOURCE,
    ATTR_MEDIA_REPEAT,
    ATTR_MEDIA_SEEK_POSITION,
    ATTR_MEDIA_SHUFFLE,
    ATTR_MEDIA_VOLUME_LEVEL,
    ATTR_MEDIA_VOLUME_MUTED,
    DOMAIN as MP,
)
from homeassistant.const import ATTR_ENTITY_ID, CONF_HOST, CONF_PORT
from homeassistant.core import HomeAssistant
from homeassistant.data_entry_flow import FlowResultType
from homeassistant.helpers import device_registry as dr, entity_registry as er
from homeassistant.helpers.service_info.zeroconf import ZeroconfServiceInfo
from pytest_homeassistant_custom_component.common import async_capture_events

from conftest import HOST, PORT
from custom_components.hearth.const import CONF_SSL, DOMAIN, EVENT_TRACK_ENDED, EVENT_TRACK_STARTED
from helpers import hearth, quiet, server_id, setup_entry, until


async def speakers(hass: HomeAssistant) -> dict[str, str]:
    """Output id → entity id of the media players."""
    reg = er.async_get(hass)
    sid = await server_id(hass)
    return {e.unique_id[len(sid) + 1 :]: e.entity_id for e in reg.entities.values() if e.platform == DOMAIN and e.domain == MP}


async def outputs(hass: HomeAssistant) -> list[dict]:
    return sorted([o for o in (await hearth(hass, "/api/outputs"))[1] if o["kind"] == "null"], key=lambda o: o["name"])


async def zone_of(hass: HomeAssistant, output_id: str) -> dict:
    return next(z for z in (await hearth(hass, "/api/zones"))[1] if any(o["id"] == output_id for o in z["outputs"]))


async def long_album(hass: HomeAssistant) -> dict:
    return next(a for a in (await hearth(hass, "/api/albums"))[1] if a["title"] == "Long Tones")


async def call(hass: HomeAssistant, service: str, entity_id: str, **data):
    await hass.services.async_call(MP, service, {ATTR_ENTITY_ID: entity_id, **data}, blocking=True)


async def test_user_flow_without_login(hass: HomeAssistant) -> None:
    """By hand: the address; a server without users needs no login."""
    result = await hass.config_entries.flow.async_init(DOMAIN, context={"source": config_entries.SOURCE_USER})
    assert result["type"] is FlowResultType.FORM and result["step_id"] == "user"
    bad = await hass.config_entries.flow.async_configure(result["flow_id"], {CONF_HOST: HOST, CONF_PORT: 1, CONF_SSL: False})
    assert bad["type"] is FlowResultType.FORM and bad["errors"] == {"base": "cannot_connect"}
    done = await hass.config_entries.flow.async_configure(result["flow_id"], {CONF_HOST: HOST, CONF_PORT: PORT, CONF_SSL: False})
    assert done["type"] is FlowResultType.CREATE_ENTRY, done
    assert done["result"].unique_id == await server_id(hass)
    assert done["data"][CONF_HOST] == HOST and done["data"]["token"] is None
    await hass.async_block_till_done()
    again = await hass.config_entries.flow.async_init(DOMAIN, context={"source": config_entries.SOURCE_USER})
    again = await hass.config_entries.flow.async_configure(again["flow_id"], {CONF_HOST: HOST, CONF_PORT: PORT, CONF_SSL: False})
    assert again["type"] is FlowResultType.ABORT and again["reason"] == "already_configured"
    await hass.config_entries.async_unload(done["result"].entry_id)


async def test_zeroconf(hass: HomeAssistant) -> None:
    """Found on the network (mDNS `_hearth._tcp`): asked to confirm, then set up."""
    sid = await server_id(hass)
    info = ZeroconfServiceInfo(
        ip_address=ip_address(HOST), ip_addresses=[ip_address(HOST)], port=PORT, hostname="hearth.local.",
        type="_hearth._tcp.local.", name="Hearth Test._hearth._tcp.local.", properties={"id": sid, "version": "0.1.0", "api": "1"},
    )
    result = await hass.config_entries.flow.async_init(DOMAIN, context={"source": config_entries.SOURCE_ZEROCONF}, data=info)
    assert result["type"] is FlowResultType.FORM and result["step_id"] == "zeroconf_confirm"
    assert result["description_placeholders"] == {"name": "Hearth Test"}
    done = await hass.config_entries.flow.async_configure(result["flow_id"], {})
    assert done["type"] is FlowResultType.CREATE_ENTRY and done["result"].unique_id == sid
    await hass.async_block_till_done()
    # found again (another address): the entry follows, no second one
    info2 = ZeroconfServiceInfo(ip_address=ip_address(HOST), ip_addresses=[ip_address(HOST)], port=PORT, hostname="hearth.local.", type="_hearth._tcp.local.", name="Hearth Test._hearth._tcp.local.", properties={"id": sid})
    again = await hass.config_entries.flow.async_init(DOMAIN, context={"source": config_entries.SOURCE_ZEROCONF}, data=info2)
    assert again["type"] is FlowResultType.ABORT and again["reason"] == "already_configured"
    nothing = await hass.config_entries.flow.async_init(DOMAIN, context={"source": config_entries.SOURCE_ZEROCONF}, data=ZeroconfServiceInfo(
        ip_address=ip_address(HOST), ip_addresses=[ip_address(HOST)], port=PORT, hostname="x.local.", type="_hearth._tcp.local.", name="X._hearth._tcp.local.", properties={}))
    assert nothing["type"] is FlowResultType.ABORT and nothing["reason"] == "not_hearth"
    await hass.config_entries.async_unload(done["result"].entry_id)


async def test_entities(hass: HomeAssistant) -> None:
    """A media player per speaker (its own device, under the server's), plus the sensors."""
    await quiet(hass)
    entry = await setup_entry(hass)
    outs = await outputs(hass)
    sp = await speakers(hass)
    assert set(sp) >= {o["id"] for o in outs}
    devs = dr.async_entries_for_config_entry(dr.async_get(hass), entry.entry_id)
    server = next((d for d in devs if (DOMAIN, entry.unique_id) in d.identifiers), None)
    assert server is not None and server.manufacturer == "Hearth"
    spk = next((d for d in devs if (DOMAIN, f"{entry.unique_id}-{outs[0]['id']}") in d.identifiers), None)
    assert spk is not None and spk.via_device_id == server.id and spk.name == outs[0]["name"]
    st = hass.states.get(sp[outs[0]["id"]])
    assert st.state == "idle"
    assert st.attributes["volume_level"] == outs[0]["volume"] / 100
    lib = (await hearth(hass, "/api/status"))[1]["library"]
    sensor = next(s for s in hass.states.async_all("sensor") if s.entity_id.endswith("_library"))
    assert int(sensor.state) == lib["tracks"] and sensor.attributes["albums"] == lib["albums"]
    assert next(s for s in hass.states.async_all("binary_sensor") if "scanning" in s.entity_id).state == "off"
    assert next(s for s in hass.states.async_all("sensor") if "review" in s.entity_id).state == "0"
    assert len([s for s in hass.states.async_all("switch") if s.entity_id.endswith("party_mode")]) >= 2
    await hass.config_entries.async_unload(entry.entry_id)


async def test_now_playing_and_controls(hass: HomeAssistant) -> None:
    """What a zone plays, and every control, round-trips through Hearth."""
    await quiet(hass)
    entry = await setup_entry(hass)
    o1 = (await outputs(hass))[0]
    e1 = (await speakers(hass))[o1["id"]]
    alb = await long_album(hass)
    zone = await zone_of(hass, o1["id"])
    started = async_capture_events(hass, EVENT_TRACK_STARTED)
    ended = async_capture_events(hass, EVENT_TRACK_ENDED)
    await hearth(hass, f"/api/zones/{zone['id']}/queue", "POST", {"album_id": alb["id"], "mode": "replace"})
    assert await until(lambda: hass.states.get(e1).state == "playing")
    st = hass.states.get(e1)
    assert st.attributes["media_title"] == "Tone 1" and st.attributes["media_album_name"] == "Long Tones"
    assert st.attributes["media_duration"] == 90 and st.attributes["entity_picture"]
    assert st.attributes["zone_id"] == zone["id"] and st.attributes["queue_length"] == 3
    assert await until(lambda: len(started) == 1)
    assert started[0].data["title"] == "Tone 1" and started[0].data["entity_id"] == e1 and started[0].data["home"] == o1["id"]
    # no cover for this album: nothing, and no error (covers: see test_library)
    assert await hass.data[MP].get_entity(e1).async_get_media_image() == (None, None)

    await call(hass, "media_pause", e1)
    assert await until(lambda: hass.states.get(e1).state == "paused")
    await call(hass, "media_play", e1)
    assert await until(lambda: hass.states.get(e1).state == "playing")
    await call(hass, "media_next_track", e1)
    assert await until(lambda: hass.states.get(e1).attributes.get("media_title") == "Tone 2")
    assert await until(lambda: len(ended) >= 1 and len(started) == 2)
    assert ended[0].data["title"] == "Tone 1"
    await call(hass, "media_previous_track", e1)
    assert await until(lambda: hass.states.get(e1).attributes.get("media_title") == "Tone 1")
    await call(hass, "media_seek", e1, **{ATTR_MEDIA_SEEK_POSITION: 30})
    assert await until(lambda: 29 <= hass.states.get(e1).attributes.get("media_position", 0) <= 40)
    await call(hass, "volume_set", e1, **{ATTR_MEDIA_VOLUME_LEVEL: 0.4})
    assert await until(lambda: hass.states.get(e1).attributes.get("volume_level") == 0.4)
    assert next(o for o in (await hearth(hass, "/api/outputs"))[1] if o["id"] == o1["id"])["volume"] == 40
    await call(hass, "volume_up", e1)
    assert await until(lambda: hass.states.get(e1).attributes.get("volume_level") == 0.45)
    await call(hass, "volume_mute", e1, **{ATTR_MEDIA_VOLUME_MUTED: True})
    assert await until(lambda: hass.states.get(e1).attributes.get("is_volume_muted") is True)
    await call(hass, "volume_mute", e1, **{ATTR_MEDIA_VOLUME_MUTED: False})
    await call(hass, "shuffle_set", e1, **{ATTR_MEDIA_SHUFFLE: True})
    assert await until(lambda: hass.states.get(e1).attributes.get("shuffle") is True)
    await call(hass, "shuffle_set", e1, **{ATTR_MEDIA_SHUFFLE: False})
    await call(hass, "repeat_set", e1, **{ATTR_MEDIA_REPEAT: "one"})
    assert await until(lambda: hass.states.get(e1).attributes.get("repeat") == "one")
    await call(hass, "repeat_set", e1, **{ATTR_MEDIA_REPEAT: "off"})
    await call(hass, "media_stop", e1)
    assert await until(lambda: hass.states.get(e1).state == "idle")
    await call(hass, "clear_playlist", e1)
    assert await until(lambda: hass.states.get(e1).attributes.get("queue_length") == 0)
    await hass.config_entries.async_unload(entry.entry_id)


async def test_grouping(hass: HomeAssistant) -> None:
    """Joining groups the speakers in Hearth; unjoining splits them; entities stay."""
    entry = await setup_entry(hass)
    o1, o2 = (await outputs(hass))[:2]
    sp = await speakers(hass)
    e1, e2 = sp[o1["id"]], sp[o2["id"]]
    await call(hass, "join", e1, **{ATTR_GROUP_MEMBERS: [e2]})
    assert await until(lambda: sorted(hass.states.get(e1).attributes.get("group_members", [])) == sorted([e1, e2]))
    assert hass.states.get(e2).attributes["group_members"] == hass.states.get(e1).attributes["group_members"]
    z = await zone_of(hass, o1["id"])
    assert len(z["outputs"]) == 2 and z["home"] == o1["id"]
    await call(hass, "unjoin", e2)
    assert await until(lambda: hass.states.get(e1).attributes.get("group_members") == [e1] and hass.states.get(e2).attributes.get("group_members") == [e2])
    assert (await speakers(hass))[o2["id"]] == e2
    await hass.config_entries.async_unload(entry.entry_id)


class _Quiet(http.server.SimpleHTTPRequestHandler):
    def log_message(self, *a):
        pass


async def test_sources(hass: HomeAssistant, tmp_path) -> None:
    """Saved radio stations are sources; picking one plays it."""
    (tmp_path / "station.wav").write_bytes(_wav())
    handler = lambda *a, **k: _Quiet(*a, directory=str(tmp_path), **k)
    srv = http.server.ThreadingHTTPServer(("127.0.0.1", 0), handler)
    t = threading.Thread(target=srv.serve_forever, name="waitpid-test-http", daemon=True)
    t.start()
    try:
        await hearth(hass, "/api/radio/stations", "POST", {"uuid": "test-station", "name": "Test FM", "url": f"http://127.0.0.1:{srv.server_address[1]}/station.wav"})
        entry = await setup_entry(hass)
        o1 = (await outputs(hass))[0]
        e1 = (await speakers(hass))[o1["id"]]
        assert "Radio: Test FM" in hass.states.get(e1).attributes["source_list"]
        await call(hass, "select_source", e1, **{ATTR_INPUT_SOURCE: "Radio: Test FM"})
        assert await until(lambda: hass.states.get(e1).attributes.get("source") == "Radio: Test FM")
        await call(hass, "media_stop", e1)
        await hass.config_entries.async_unload(entry.entry_id)
    finally:
        srv.shutdown()
        srv.server_close()
        t.join(5)


def _wav(seconds: int = 20) -> bytes:
    """Silence as a WAV file (16-bit stereo, 44.1 kHz)."""
    import struct

    data = b"\0" * (44100 * 4 * seconds)
    return b"RIFF" + struct.pack("<I", 36 + len(data)) + b"WAVEfmt " + struct.pack("<IHHIIHH", 16, 1, 2, 44100, 44100 * 4, 4, 16) + b"data" + struct.pack("<I", len(data)) + data


async def test_reconnect(hass: HomeAssistant) -> None:
    """The live connection drops: entities go unavailable, then come back with fresh state."""
    entry = await setup_entry(hass)
    coordinator = entry.runtime_data.coordinator
    o1 = (await outputs(hass))[0]
    e1 = (await speakers(hass))[o1["id"]]
    await coordinator.stop()
    coordinator.last_update_success = False
    coordinator.async_update_listeners()
    await hass.async_block_till_done()
    assert hass.states.get(e1).state == "unavailable"
    coordinator.start()
    assert await until(lambda: hass.states.get(e1).state not in ("unavailable", None))
    await hass.config_entries.async_unload(entry.entry_id)
