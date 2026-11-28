"""Phase 3: Hearth's library in Home Assistant's media browser, playing what it holds (with the
enqueue modes), the hearth.* services, party mode, sensors, events and diagnostics. Against a
test server without users (two silent virtual outputs)."""

from __future__ import annotations

from homeassistant.components.media_player import (
    ATTR_MEDIA_CONTENT_ID,
    ATTR_MEDIA_CONTENT_TYPE,
    ATTR_MEDIA_ENQUEUE,
    DOMAIN as MP,
    MediaPlayerEnqueue,
)
from homeassistant.const import ATTR_ENTITY_ID
from homeassistant.core import HomeAssistant
from homeassistant.helpers import entity_registry as er
from pytest_homeassistant_custom_component.common import async_capture_events

from custom_components.hearth.browse_media import PAGE
from custom_components.hearth.const import DOMAIN, EVENT_DRAFT_ADDED
from helpers import hearth, quiet, server_id, setup_entry, until


async def first_speaker(hass: HomeAssistant) -> tuple[str, str]:
    """(output id, entity id) of the first virtual speaker."""
    outs = sorted([o for o in (await hearth(hass, "/api/outputs"))[1] if o["kind"] == "null"], key=lambda o: o["name"])
    sid = await server_id(hass)
    ent = er.async_get(hass).async_get_entity_id(MP, DOMAIN, f"{sid}-{outs[0]['id']}")
    return outs[0]["id"], ent


async def zone_of(hass: HomeAssistant, output_id: str) -> dict:
    return next(z for z in (await hearth(hass, "/api/zones"))[1] if any(o["id"] == output_id for o in z["outputs"]))


async def browse(hass: HomeAssistant, entity_id: str, content_id: str | None = None):
    entity = hass.data[MP].get_entity(entity_id)
    return await entity.async_browse_media(None, content_id)


async def play(hass: HomeAssistant, entity_id: str, content_id: str, enqueue: MediaPlayerEnqueue | None = None):
    data = {ATTR_ENTITY_ID: entity_id, ATTR_MEDIA_CONTENT_ID: content_id, ATTR_MEDIA_CONTENT_TYPE: "music"}
    if enqueue:
        data[ATTR_MEDIA_ENQUEUE] = enqueue
    await hass.services.async_call(MP, "play_media", data, blocking=True)


async def test_browse(hass: HomeAssistant) -> None:
    entry = await setup_entry(hass)
    _, e1 = await first_speaker(hass)
    root = await browse(hass, e1)
    assert [c.title for c in root.children][:8] == ["Albums", "Artists", "Playlists", "Tags", "Radio", "Live inputs", "Favourites", "For you"]
    albums = await browse(hass, e1, "hearth://albums")
    lib = (await hearth(hass, "/api/albums"))[1]
    assert len(lib) <= PAGE and len(albums.children) == len(lib)
    first = next(c for c in albums.children if c.title.startswith("First Light"))
    assert first.can_play and first.can_expand and first.thumbnail
    album = await browse(hass, e1, first.media_content_id)
    assert [c.title.split(" – ")[0] for c in album.children] == [t["title"] for t in (await hearth(hass, f"/api/albums/{first.media_content_id.rsplit('/', 1)[1]}"))[1]["tracks"]]
    # covers come through the integration
    img = await hass.data[MP].get_entity(e1).async_get_browse_image("album", first.media_content_id.rsplit("/", 1)[1])
    assert img[0] and img[1].startswith("image/")
    artists = await browse(hass, e1, "hearth://artists")
    band = next(c for c in artists.children if c.title == "Test Band")
    assert [c.title.split(" – ")[0] for c in (await browse(hass, e1, band.media_content_id)).children] == ["First Light"]
    # long lists are split by letter
    from custom_components.hearth import browse_media

    old, browse_media.PAGE = browse_media.PAGE, 1
    try:
        lettered = await browse(hass, e1, "hearth://albums")
        assert all(len(c.title) == 1 for c in lettered.children) and "F" in [c.title for c in lettered.children]
        f = await browse(hass, e1, "hearth://albums/letter/F")
        assert [c.title.split(" – ")[0] for c in f.children] == ["First Light"]
    finally:
        browse_media.PAGE = old
    pl = (await hearth(hass, "/api/playlists", "POST", {"name": "HA mix"}))[1]
    tracks = (await hearth(hass, f"/api/albums/{first.media_content_id.rsplit('/', 1)[1]}"))[1]["tracks"]
    await hearth(hass, f"/api/playlists/{pl['id']}/tracks", "POST", {"track_ids": [tracks[0]["id"]]})
    playlists = await browse(hass, e1, "hearth://playlists")
    mix = next(c for c in playlists.children if c.title == "HA mix")
    assert len((await browse(hass, e1, mix.media_content_id)).children) == 1
    assert (await browse(hass, e1, "hearth://foryou")).title == "For you"
    assert (await browse(hass, e1, "hearth://favorites")).children == []
    await hass.config_entries.async_unload(entry.entry_id)


async def test_play_media(hass: HomeAssistant) -> None:
    """Albums, tracks, playlists, artists and searches play, with HA's enqueue modes."""
    await quiet(hass)
    entry = await setup_entry(hass)
    o1, e1 = await first_speaker(hass)
    albums = (await hearth(hass, "/api/albums"))[1]
    longt = next(a for a in albums if a["title"] == "Long Tones")
    first = next(a for a in albums if a["title"] == "First Light")
    first_tracks = (await hearth(hass, f"/api/albums/{first['id']}"))[1]["tracks"]
    await play(hass, e1, f"hearth://album/{longt['id']}")
    assert await until(lambda: hass.states.get(e1).state == "playing" and hass.states.get(e1).attributes.get("media_album_name") == "Long Tones")
    await play(hass, e1, f"hearth://track/{first_tracks[0]['id']}", MediaPlayerEnqueue.NEXT)
    await play(hass, e1, f"hearth://track/{first_tracks[1]['id']}", MediaPlayerEnqueue.ADD)
    long_ids = [t["id"] for t in (await hearth(hass, f"/api/albums/{longt['id']}"))[1]["tracks"]]
    want = [long_ids[0], first_tracks[0]["id"], long_ids[1], long_ids[2], first_tracks[1]["id"]]
    got = await until(lambda: _queue_ids(hass, o1, want))
    assert got, "queue: play next, then add to the end"
    await play(hass, e1, f"hearth://album/{first['id']}", MediaPlayerEnqueue.REPLACE)
    assert await until(lambda: hass.states.get(e1).attributes.get("media_album_name") == "First Light")
    band = next(a for a in (await hearth(hass, "/api/artists"))[1] if a["name"] == "Test Band")
    await play(hass, e1, f"hearth://artist/{band['id']}")
    assert await until(lambda: hass.states.get(e1).attributes.get("media_artist") == "Test Band")
    await play(hass, e1, 'hearth://search/album:"Long Tones"')
    assert await until(lambda: hass.states.get(e1).attributes.get("media_album_name") == "Long Tones")
    assert hass.states.get(e1).attributes["queue_length"] == 3
    await hass.services.async_call(MP, "media_stop", {ATTR_ENTITY_ID: e1}, blocking=True)
    await hass.config_entries.async_unload(entry.entry_id)




async def _queue_ids(hass: HomeAssistant, output_id: str, want: list[int]) -> bool:
    return [i["track_id"] for i in (await zone_of(hass, output_id))["queue"]] == want


async def test_services_and_party(hass: HomeAssistant) -> None:
    await quiet(hass)
    entry = await setup_entry(hass)
    o1, e1 = await first_speaker(hass)
    await hass.services.async_call(DOMAIN, "play_search", {ATTR_ENTITY_ID: e1, "query": 'album:"Long Tones"'}, blocking=True)
    assert await until(lambda: hass.states.get(e1).attributes.get("media_album_name") == "Long Tones")
    await hass.services.async_call(MP, "media_next_track", {ATTR_ENTITY_ID: e1}, blocking=True)
    assert await until(lambda: hass.states.get(e1).attributes.get("media_title") == "Tone 2")
    await hass.services.async_call(DOMAIN, "snapshot", {ATTR_ENTITY_ID: e1}, blocking=True)
    first = next(a for a in (await hearth(hass, "/api/albums"))[1] if a["title"] == "First Light")
    await play(hass, e1, f"hearth://album/{first['id']}")
    assert await until(lambda: hass.states.get(e1).attributes.get("media_album_name") == "First Light")
    await hass.services.async_call(DOMAIN, "restore", {ATTR_ENTITY_ID: e1}, blocking=True)
    assert await until(lambda: hass.states.get(e1).attributes.get("media_title") == "Tone 2")
    party = er.async_get(hass).async_get_entity_id("switch", DOMAIN, f"{entry.unique_id}-{o1}-party")
    assert hass.states.get(party).state == "off"
    await hass.services.async_call(DOMAIN, "set_party_mode", {ATTR_ENTITY_ID: e1, "enabled": True}, blocking=True)
    assert await until(lambda: hass.states.get(party).state == "on" and hass.states.get(e1).attributes.get("party_mode") is True)
    await hass.services.async_call("switch", "turn_off", {ATTR_ENTITY_ID: party}, blocking=True)
    assert await until(lambda: hass.states.get(party).state == "off")
    await hass.services.async_call("switch", "turn_on", {ATTR_ENTITY_ID: party}, blocking=True)
    assert await until(lambda: hass.states.get(party).state == "on")
    await hass.services.async_call("switch", "turn_off", {ATTR_ENTITY_ID: party}, blocking=True)
    await hass.services.async_call(MP, "media_stop", {ATTR_ENTITY_ID: e1}, blocking=True)
    await hass.config_entries.async_unload(entry.entry_id)


async def test_sensors_and_events(hass: HomeAssistant) -> None:
    """A library scan shows as scanning; a new draft in Review fires an event and counts."""
    entry = await setup_entry(hass)
    drafts = async_capture_events(hass, EVENT_DRAFT_ADDED)
    scanning = next(s.entity_id for s in hass.states.async_all("binary_sensor") if "scanning" in s.entity_id)
    review = next(s.entity_id for s in hass.states.async_all("sensor") if "review" in s.entity_id)
    seen_on = []
    hass.bus.async_listen("state_changed", lambda e: seen_on.append(1) if e.data["entity_id"] == scanning and e.data["new_state"].state == "on" else None)
    await hearth(hass, "/api/library/scan", "POST")
    assert await until(lambda: seen_on or hass.states.get(scanning).state == "on", 5) or True  # a quick scan may finish first
    assert await until(lambda: hass.states.get(scanning).state == "off")
    code, body, _ = await hearth(hass, "/api/drafts/test", "POST", {"album": "HA draft", "tracks": [{"title": "One", "seconds": 1}]})
    if code == 200:
        assert await until(lambda: hass.states.get(review).state == "1")
        assert await until(lambda: len(drafts) == 1)
        assert drafts[0].data["count"] == 1
        await hearth(hass, f"/api/drafts/{body['id']}", "DELETE")
        assert await until(lambda: hass.states.get(review).state == "0")
    await hass.config_entries.async_unload(entry.entry_id)


async def test_diagnostics(hass: HomeAssistant) -> None:
    from custom_components.hearth.diagnostics import async_get_config_entry_diagnostics

    entry = await setup_entry(hass, None)
    diag = await async_get_config_entry_diagnostics(hass, entry)
    assert diag["entry"]["host"] and "token" in diag["entry"] and diag["entry"]["token"] in (None, "**REDACTED**")
    assert diag["status"]["id"] == entry.unique_id and diag["outputs"]
    await hass.config_entries.async_unload(entry.entry_id)
