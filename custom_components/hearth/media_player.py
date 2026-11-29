"""Hearth's speakers as media players.

Each speaker (Hearth output) is one media player, like Sonos speakers in Home Assistant: its
volume is its own, while playback, the queue, shuffle and repeat belong to the zone it is in.
Grouped speakers list each other in `group_members`; joining and unjoining groups them in
Hearth. A speaker keeps its entity through grouping, ungrouping and restarts.
"""

from __future__ import annotations

import logging
from typing import Any

from homeassistant.components import media_source
from homeassistant.components.media_player import (
    ATTR_MEDIA_ANNOUNCE,
    ATTR_MEDIA_ENQUEUE,
    ATTR_MEDIA_EXTRA,
    BrowseMedia,
    MediaPlayerEnqueue,
    MediaPlayerEntity,
    MediaPlayerEntityFeature,
    MediaPlayerState,
    MediaType,
    RepeatMode,
    async_process_play_media_url,
)
from homeassistant.core import HomeAssistant, callback
from homeassistant.exceptions import HomeAssistantError, ServiceValidationError
from homeassistant.helpers import entity_registry as er
from homeassistant.helpers.device_registry import DeviceInfo
from homeassistant.helpers.entity_platform import AddEntitiesCallback
from homeassistant.helpers.update_coordinator import CoordinatorEntity

from . import HearthConfigEntry
from .api import HearthError
from .browse_media import async_browse, parse_id
from .const import DOMAIN, MANUFACTURER
from .coordinator import HearthCoordinator

_LOGGER = logging.getLogger(__name__)

FEATURES = (
    MediaPlayerEntityFeature.PLAY
    | MediaPlayerEntityFeature.PAUSE
    | MediaPlayerEntityFeature.STOP
    | MediaPlayerEntityFeature.NEXT_TRACK
    | MediaPlayerEntityFeature.PREVIOUS_TRACK
    | MediaPlayerEntityFeature.SEEK
    | MediaPlayerEntityFeature.VOLUME_SET
    | MediaPlayerEntityFeature.VOLUME_STEP
    | MediaPlayerEntityFeature.VOLUME_MUTE
    | MediaPlayerEntityFeature.SHUFFLE_SET
    | MediaPlayerEntityFeature.REPEAT_SET
    | MediaPlayerEntityFeature.SELECT_SOURCE
    | MediaPlayerEntityFeature.CLEAR_PLAYLIST
    | MediaPlayerEntityFeature.BROWSE_MEDIA
    | MediaPlayerEntityFeature.PLAY_MEDIA
    | MediaPlayerEntityFeature.MEDIA_ENQUEUE
    | MediaPlayerEntityFeature.GROUPING
    | MediaPlayerEntityFeature.MEDIA_ANNOUNCE
)

REPEAT_TO_HA = {"off": RepeatMode.OFF, "all": RepeatMode.ALL, "one": RepeatMode.ONE}
REPEAT_FROM_HA = {v: k for k, v in REPEAT_TO_HA.items()}
ENQUEUE = {
    MediaPlayerEnqueue.PLAY: "replace",
    MediaPlayerEnqueue.REPLACE: "replace",
    MediaPlayerEnqueue.NEXT: "next",
    MediaPlayerEnqueue.ADD: "append",
}
VOLUME_STEP = 5
RADIO = "Radio: "


async def async_setup_entry(hass: HomeAssistant, entry: HearthConfigEntry, add: AddEntitiesCallback) -> None:
    coordinator = entry.runtime_data.coordinator
    known: set[str] = set()

    @callback
    def new_speakers() -> None:
        fresh = [oid for oid in coordinator.data.outputs if oid not in known]
        if fresh:
            known.update(fresh)
            add(HearthSpeaker(coordinator, oid) for oid in fresh)

    new_speakers()
    entry.async_on_unload(coordinator.async_add_listener(new_speakers))


def server_device(coordinator: HearthCoordinator) -> DeviceInfo:
    st = coordinator.data.status if coordinator.data else {}
    return DeviceInfo(
        identifiers={(DOMAIN, coordinator.server_id)},
        name=st.get("server_name") or "Hearth",
        manufacturer=MANUFACTURER,
        model="Hearth server",
        sw_version=st.get("version"),
        configuration_url=coordinator.client.base,
    )


def speaker_device(coordinator: HearthCoordinator, output_id: str) -> DeviceInfo:
    out = coordinator.data.outputs.get(output_id, {}) if coordinator.data else {}
    return DeviceInfo(
        identifiers={(DOMAIN, f"{coordinator.server_id}-{output_id}")},
        name=out.get("name") or output_id,
        manufacturer=MANUFACTURER,
        model=str(out.get("kind", "speaker")).replace("_", " ").title(),
        via_device=(DOMAIN, coordinator.server_id),
    )


class HearthSpeaker(CoordinatorEntity[HearthCoordinator], MediaPlayerEntity):
    """One Hearth speaker, and the zone it plays in."""

    _attr_has_entity_name = True
    _attr_name = None
    _attr_supported_features = FEATURES
    _attr_media_content_type = MediaType.MUSIC

    def __init__(self, coordinator: HearthCoordinator, output_id: str) -> None:
        super().__init__(coordinator)
        self.output_id = output_id
        self._attr_unique_id = f"{coordinator.server_id}-{output_id}"
        self._attr_device_info = speaker_device(coordinator, output_id)

    async def async_added_to_hass(self) -> None:
        await super().async_added_to_hass()
        self.coordinator.entity_ids[self.output_id] = self.entity_id

    # ---- what it shows

    @property
    def _output(self) -> dict[str, Any] | None:
        return self.coordinator.data.outputs.get(self.output_id) if self.coordinator.data else None

    @property
    def _zone(self) -> dict[str, Any] | None:
        return self.coordinator.data.zone_of(self.output_id) if self.coordinator.data else None

    def _zone_id(self) -> str:
        zone = self._zone
        if zone is None:
            raise ServiceValidationError(f"{self.name} isn't in a zone (switched off in Hearth?)")
        return zone["id"]

    @property
    def available(self) -> bool:
        return super().available and self._output is not None

    @property
    def state(self) -> MediaPlayerState:
        zone = self._zone
        if zone is None:
            return MediaPlayerState.OFF
        return {"playing": MediaPlayerState.PLAYING, "paused": MediaPlayerState.PAUSED}.get(zone.get("state"), MediaPlayerState.IDLE)

    @property
    def volume_level(self) -> float | None:
        out = self._output
        return None if out is None else out.get("volume", 0) / 100

    @property
    def is_volume_muted(self) -> bool | None:
        out = self._output
        return None if out is None else bool(out.get("muted"))

    def _now(self) -> dict[str, Any] | None:
        zone = self._zone
        if not zone or zone.get("state") == "stopped":
            return None
        return zone.get("now_playing")

    @property
    def media_title(self) -> str | None:
        zone, np = self._zone, self._now()
        if np is None:
            return None
        rec = zone.get("recognized") if zone else None
        if rec:
            return rec.get("title")
        if zone and zone.get("live_title") and np.get("source") == "radio":
            return zone["live_title"]
        return np.get("title")

    @property
    def media_artist(self) -> str | None:
        zone, np = self._zone, self._now()
        if np is None:
            return None
        rec = zone.get("recognized") if zone else None
        return (rec or np).get("artist") or None

    @property
    def media_album_name(self) -> str | None:
        zone, np = self._zone, self._now()
        if np is None:
            return None
        rec = zone.get("recognized") if zone else None
        return (rec or np).get("album") or None

    @property
    def media_content_id(self) -> str | None:
        np = self._now()
        if np is None:
            return None
        if np.get("track_id"):
            return f"hearth://track/{np['track_id']}"
        return np.get("stream_url")

    @property
    def media_duration(self) -> float | None:
        np = self._now()
        return np["duration_ms"] / 1000 if np and np.get("duration_ms") else None

    @property
    def media_position(self) -> float | None:
        zone = self._zone
        if zone is None or self._now() is None:
            return None
        return zone.get("position_ms", 0) / 1000

    @property
    def media_position_updated_at(self):
        zone = self._zone
        return self.coordinator.data.positions_at.get(zone["id"]) if zone else None

    @property
    def media_image_url(self) -> str | None:
        return self._art_path()

    @property
    def media_image_remotely_accessible(self) -> bool:
        return False

    def _art_path(self) -> str | None:
        np = self._now()
        if np is None:
            return None
        zone = self._zone or {}
        if zone.get("input"):
            return f"/api/inputs/{zone['input']}/art"
        art = np.get("art_url")
        if art:
            return art
        if np.get("album_id"):
            return f"/api/albums/{np['album_id']}/art"
        return None

    async def async_get_media_image(self) -> tuple[bytes | None, str | None]:
        path = self._art_path()
        if not path:
            return None, None
        got = await self.coordinator.client.get_bytes(path)
        return got if got else (None, None)

    @property
    def shuffle(self) -> bool | None:
        zone = self._zone
        return None if zone is None else bool(zone.get("shuffle"))

    @property
    def repeat(self) -> RepeatMode | None:
        zone = self._zone
        return None if zone is None else REPEAT_TO_HA.get(zone.get("repeat", "off"), RepeatMode.OFF)

    @property
    def source_list(self) -> list[str]:
        data = self.coordinator.data
        return [i["name"] for i in data.inputs] + [RADIO + s["name"] for s in data.stations]

    @property
    def source(self) -> str | None:
        zone, np = self._zone, self._now()
        if zone is None or np is None:
            return None
        if zone.get("input"):
            return next((i["name"] for i in self.coordinator.data.inputs if i["id"] == zone["input"]), None)
        if np.get("source") == "radio":
            return RADIO + np.get("title", "")
        return None

    @property
    def group_members(self) -> list[str]:
        zone = self._zone
        if zone is None:
            return []
        ids = self.coordinator.entity_ids
        return [ids[o["id"]] for o in zone.get("outputs", []) if o.get("id") in ids]

    @property
    def extra_state_attributes(self) -> dict[str, Any]:
        zone = self._zone
        if zone is None:
            return {}
        return {"zone_id": zone["id"], "zone_name": zone.get("name"), "party_mode": zone.get("party") is not None, "queue_length": len(zone.get("queue", []))}

    # ---- controls

    async def _call(self, coro) -> None:
        try:
            await coro
        except HearthError as err:
            raise HomeAssistantError(f"Hearth: {err}") from err

    async def _control(self, action: str, **args: Any) -> None:
        await self._call(self.coordinator.client.control(self._zone_id(), action, **args))

    async def async_media_play(self) -> None:
        await self._control("play")

    async def async_media_pause(self) -> None:
        await self._control("pause")

    async def async_media_stop(self) -> None:
        await self._control("stop")

    async def async_media_next_track(self) -> None:
        await self._control("next")

    async def async_media_previous_track(self) -> None:
        await self._control("previous")

    async def async_media_seek(self, position: float) -> None:
        await self._control("seek", position_ms=int(position * 1000))

    async def async_set_shuffle(self, shuffle: bool) -> None:
        await self._control("shuffle", enabled=shuffle)

    async def async_set_repeat(self, repeat: RepeatMode) -> None:
        await self._control("repeat", mode=REPEAT_FROM_HA[repeat])

    async def async_set_volume_level(self, volume: float) -> None:
        await self._call(self.coordinator.client.output_volume(self.output_id, volume=round(volume * 100)))

    async def async_volume_up(self) -> None:
        await self._call(self.coordinator.client.output_volume(self.output_id, delta=VOLUME_STEP))

    async def async_volume_down(self) -> None:
        await self._call(self.coordinator.client.output_volume(self.output_id, delta=-VOLUME_STEP))

    async def async_mute_volume(self, mute: bool) -> None:
        await self._call(self.coordinator.client.output_volume(self.output_id, muted=mute))

    async def async_clear_playlist(self) -> None:
        await self._call(self.coordinator.client.clear(self._zone_id()))

    async def async_select_source(self, source: str) -> None:
        data = self.coordinator.data
        zone = self._zone_id()
        if source.startswith(RADIO):
            station = next((s for s in data.stations if RADIO + s["name"] == source), None)
            if station:
                return await self._call(self.coordinator.client.play_radio(zone, station))
        inp = next((i for i in data.inputs if i["name"] == source), None)
        if inp is None:
            raise ServiceValidationError(f"Hearth has no source called {source}")
        await self._call(self.coordinator.client.play_input(zone, inp["id"]))

    # ---- grouping

    async def async_join_players(self, group_members: list[str]) -> None:
        reg = er.async_get(self.hass)
        outputs: list[str] = []
        for entity_id in group_members:
            ent = reg.async_get(entity_id)
            if ent is None or ent.platform != DOMAIN or not ent.unique_id.startswith(f"{self.coordinator.server_id}-"):
                raise ServiceValidationError(f"{entity_id} isn't a speaker of this Hearth server")
            oid = ent.unique_id[len(self.coordinator.server_id) + 1 :]
            if oid != self.output_id:
                outputs.append(oid)
        if outputs:
            await self._call(self.coordinator.client.group(self._zone_id(), outputs))

    async def async_unjoin_player(self) -> None:
        zone = self._zone
        if zone and len(zone.get("outputs", [])) > 1:
            await self._call(self.coordinator.client.split(zone["id"], self.output_id))

    # ---- playing things

    async def async_play_media(self, media_type: MediaType | str, media_id: str, **kwargs: Any) -> None:
        mode = ENQUEUE.get(kwargs.get(ATTR_MEDIA_ENQUEUE) or MediaPlayerEnqueue.REPLACE, "replace")
        zone = self._zone_id()
        client = self.coordinator.client
        if kwargs.get(ATTR_MEDIA_ANNOUNCE):
            # TTS and "announce": the music ducks (or pauses, as set in Hearth) and continues
            if media_source.is_media_source_id(media_id):
                item = await media_source.async_resolve_media(self.hass, media_id, self.entity_id)
                media_id = item.url
            media_id = async_process_play_media_url(self.hass, media_id)
            if not media_id.startswith(("http://", "https://")):
                raise ServiceValidationError("Hearth can only announce audio at an http(s) address")
            extra = kwargs.get(ATTR_MEDIA_EXTRA) or {}
            volume = extra.get("volume")
            if isinstance(volume, (int, float)):
                # 0–1 like media_player volumes, or 0–100 like Hearth's slider
                volume = round(volume * 100) if volume <= 1 else round(volume)
            else:
                volume = None
            return await self._call(client.announce(zone, media_id, volume))
        if media_source.is_media_source_id(media_id):
            item = await media_source.async_resolve_media(self.hass, media_id, self.entity_id)
            media_id = async_process_play_media_url(self.hass, item.url)
            return await self._call(client.play_url(zone, media_id, mode))
        if media_id.startswith(("http://", "https://")):
            return await self._call(client.play_url(zone, media_id, mode))
        kind, ident = parse_id(media_id)
        if kind == "album":
            return await self._call(client.queue(zone, mode, album_id=int(ident)))
        if kind == "track":
            return await self._call(client.queue(zone, mode, track_ids=[int(ident)]))
        if kind == "playlist":
            return await self._call(client.queue(zone, mode, playlist_id=int(ident)))
        if kind == "tag":
            return await self._call(client.queue(zone, mode, tag_id=int(ident)))
        if kind in ("search", "query"):
            return await self._call(client.queue(zone, mode, query=ident))
        if kind == "artist":
            # the artist's albums, then their tracks on other albums (compilations, features)
            try:
                artist = await client.get(f"/api/artists/{int(ident)}")
                ids: list[int] = []
                for alb in await client.get("/api/albums", artist_id=int(ident)):
                    ids += [t["id"] for t in (await client.get(f"/api/albums/{alb['id']}"))["tracks"]]
            except HearthError as err:
                raise HomeAssistantError(f"Hearth: {err}") from err
            ids += [t["id"] for t in artist.get("tracks", []) if t["id"] not in ids]
            if not ids:
                raise ServiceValidationError("that artist has no tracks in Hearth")
            return await self._call(client.queue(zone, mode, track_ids=ids))
        if kind == "radio":
            await self.coordinator.refresh_sources()
            station = next((s for s in self.coordinator.data.stations if s["uuid"] == ident), None)
            if station is None:
                raise ServiceValidationError("that radio station isn't saved in Hearth")
            return await self._call(client.play_radio(zone, station))
        if kind == "input":
            return await self._call(client.play_input(zone, ident))
        if kind == "foryouplugin":
            # a plugin's mix, smart playlist or radio: Hearth asks the plugin for the tracks and
            # queues them with this integration's rights (a radio keeps going on its own)
            plugin, _, item = ident.partition("/")
            return await self._call(client.request("POST", f"/api/foryou/plugins/{plugin}/{item}/play", {"zone": zone, "mode": mode}))
        raise ServiceValidationError(f"Hearth can't play {media_id}")

    # ---- hearth.* services

    async def async_play_search(self, query: str, enqueue: MediaPlayerEnqueue = MediaPlayerEnqueue.REPLACE) -> None:
        """Play what a search finds (Hearth's search syntax, e.g. `genre:jazz year:>1990`)."""
        await self._call(self.coordinator.client.queue(self._zone_id(), ENQUEUE.get(enqueue, "replace"), query=query))

    async def async_set_party_mode(self, enabled: bool) -> None:
        await self._call(self.coordinator.client.party(self._zone_id(), enabled))

    async def async_snapshot(self) -> None:
        """Save the zone's queue, position, shuffle/repeat and speaker volumes in Hearth."""
        await self._call(self.coordinator.client.snapshot(self._zone_id()))

    async def async_restore(self) -> None:
        await self._call(self.coordinator.client.restore(self._zone_id()))

    async def async_browse_media(self, media_content_type: MediaType | str | None = None, media_content_id: str | None = None) -> BrowseMedia:
        return await async_browse(self.hass, self, media_content_type, media_content_id)

    async def async_get_browse_image(self, media_content_type: str, media_content_id: str, media_image_id: str | None = None) -> tuple[bytes | None, str | None]:
        """Covers in the media browser, fetched with the token (Hearth's art needs a login)."""
        if media_content_type == "album" and media_content_id.isdigit():
            got = await self.coordinator.client.get_bytes(f"/api/albums/{media_content_id}/art")
            if got:
                return got
        return None, None
