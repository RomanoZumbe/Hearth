"""Automatic playlists, phase 2: plugins' rows on "For you" in Home Assistant's media browser,
played through Hearth (the Mixes plugin, on the "mixes" test library, with a test server without
users and a silent virtual output)."""

from __future__ import annotations

from homeassistant.components.media_player import ATTR_MEDIA_CONTENT_ID, ATTR_MEDIA_CONTENT_TYPE, DOMAIN as MP
from homeassistant.const import ATTR_ENTITY_ID
from homeassistant.core import HomeAssistant

from helpers import hearth, quiet, setup_entry, until
from test_library import browse, first_speaker, zone_of


async def test_plugin_rows(hass: HomeAssistant) -> None:
    """The Mixes plugin's rows are folders under For you; an item plays whole."""
    await quiet(hass)
    plugins = (await hearth(hass, "/api/plugins"))[1]["plugins"]
    p = next(x for x in plugins if x["id"] == "mixes")
    assert (await hearth(hass, "/api/plugins/mixes", "PUT", {"approve": [x["id"] for x in p["permissions"]], "enabled": True}))[0] == 200
    async def ready() -> bool:
        return (await hearth(hass, "/api/plugins/mixes/r/smart"))[0] == 200

    assert await until(ready, 15)
    entry = await setup_entry(hass)
    o1, e1 = await first_speaker(hass)
    foryou = await browse(hass, e1, "hearth://foryou")
    moods = next(c for c in foryou.children if c.title == "Moods")
    assert moods.media_content_id == "hearth://foryou/plugin:mixes:moods"
    items = (await browse(hass, e1, moods.media_content_id)).children
    calm = next(c for c in items if c.title.startswith("Calm"))
    assert calm.can_play and calm.media_content_id == "hearth://foryouplugin/mixes/mix-mood-calm"
    want = (await hearth(hass, "/api/foryou/plugins/mixes/mix-mood-calm/tracks"))[1]["tracks"]
    await hass.services.async_call(MP, "play_media", {ATTR_ENTITY_ID: e1, ATTR_MEDIA_CONTENT_TYPE: "playlist", ATTR_MEDIA_CONTENT_ID: calm.media_content_id}, blocking=True)
    z = await zone_of(hass, o1)
    assert [q["track_id"] for q in z["queue"]] == want
    await hearth(hass, f"/api/zones/{z['id']}/control", "POST", {"action": "stop"})
    await hass.config_entries.async_unload(entry.entry_id)
