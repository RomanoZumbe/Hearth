"""Hearth's live state, kept current from its WebSocket."""

from __future__ import annotations

import asyncio
import logging
from dataclasses import dataclass, field
from typing import Any

from homeassistant.config_entries import ConfigEntry
from homeassistant.core import HomeAssistant, callback
from homeassistant.exceptions import ConfigEntryAuthFailed
from homeassistant.helpers.update_coordinator import DataUpdateCoordinator, UpdateFailed
from homeassistant.util import dt as dt_util

from .api import HearthAuthError, HearthClient, HearthError
from .const import DOMAIN, EVENT_DRAFT_ADDED, EVENT_RIP_FINISHED, EVENT_TRACK_ENDED, EVENT_TRACK_STARTED

_LOGGER = logging.getLogger(__name__)

RECONNECT_MIN = 2
RECONNECT_MAX = 60


@dataclass
class HearthData:
    """Everything the entities read."""

    status: dict[str, Any] = field(default_factory=dict)
    zones: dict[str, dict[str, Any]] = field(default_factory=dict)
    outputs: dict[str, dict[str, Any]] = field(default_factory=dict)
    # when each zone's position was last reported
    positions_at: dict[str, Any] = field(default_factory=dict)
    drafts: int = 0
    rips: list[dict[str, Any]] = field(default_factory=list)
    inputs: list[dict[str, Any]] = field(default_factory=list)
    stations: list[dict[str, Any]] = field(default_factory=list)

    def zone_of(self, output_id: str) -> dict[str, Any] | None:
        """The zone a speaker is in right now."""
        for zone in self.zones.values():
            if any(o.get("id") == output_id for o in zone.get("outputs", [])):
                return zone
        return None


def _track_key(zone: dict[str, Any]) -> tuple | None:
    """What a zone plays, to notice when a track starts or ends."""
    np = zone.get("now_playing")
    if not np or zone.get("state") == "stopped":
        return None
    return (np.get("uid"), np.get("track_id"), np.get("title"))


class HearthCoordinator(DataUpdateCoordinator[HearthData]):
    """Holds one server's state; a background task follows its WebSocket."""

    def __init__(self, hass: HomeAssistant, entry: ConfigEntry, client: HearthClient) -> None:
        super().__init__(hass, _LOGGER, name=f"{DOMAIN} {client.host}", config_entry=entry)
        self.client = client
        self.server_id: str = entry.unique_id or entry.entry_id
        self._task: asyncio.Task | None = None
        self._stopping = False
        self._tracks: dict[str, tuple | None] = {}
        self._rip_states: dict[str, str] = {}
        # speaker (output id) -> entity id, filled in by the media players
        self.entity_ids: dict[str, str] = {}

    async def _async_update_data(self) -> HearthData:
        """A full read (first refresh, and after reconnecting)."""
        try:
            status, zones, outputs = await asyncio.gather(self.client.status(), self.client.zones(), self.client.outputs())
            drafts, rips = await self._drafts_and_rips()
            inputs, stations = await self._sources()
        except HearthAuthError as err:
            raise ConfigEntryAuthFailed(str(err)) from err
        except HearthError as err:
            raise UpdateFailed(str(err)) from err
        if status.get("authorized") is False:
            raise ConfigEntryAuthFailed("Hearth wants a login")
        if self.client.token:
            try:
                ok = await self.client.logged_in()
            except HearthError as err:
                raise UpdateFailed(str(err)) from err
            if not ok:
                raise ConfigEntryAuthFailed("Hearth no longer accepts the token")
        data = HearthData(status=status, zones={z["id"]: z for z in zones}, outputs={o["id"]: o for o in outputs}, drafts=drafts, rips=rips, inputs=inputs, stations=stations)
        now = dt_util.utcnow()
        for zid in data.zones:
            data.positions_at[zid] = now
        for zone in data.zones.values():
            self._tracks.setdefault(zone["id"], _track_key(zone))
        for r in rips:
            self._rip_states.setdefault(r.get("id", ""), r.get("state", ""))
        return data

    async def _drafts_and_rips(self) -> tuple[int, list[dict[str, Any]]]:
        """Drafts waiting in Review, and the CD drives (both optional: older servers, roles)."""
        drafts = 0
        rips: list[dict[str, Any]] = []
        try:
            d = await self.client.get("/api/drafts")
            drafts = len(d.get("drafts", [])) if isinstance(d, dict) else len(d or [])
        except HearthError:
            pass
        try:
            r = await self.client.get("/api/rips")
            rips = r.get("drives", []) if isinstance(r, dict) else list(r or [])
        except HearthError:
            pass
        return drafts, rips

    async def _sources(self) -> tuple[list[dict[str, Any]], list[dict[str, Any]]]:
        """Live inputs and saved radio stations (the media players' sources)."""
        inputs: list[dict[str, Any]] = []
        stations: list[dict[str, Any]] = []
        try:
            inputs = [i for i in await self.client.get("/api/inputs") if i.get("enabled", True)]
        except HearthError:
            pass
        try:
            stations = await self.client.get("/api/radio/stations")
        except HearthError:
            pass
        return inputs, stations

    async def refresh_sources(self) -> None:
        if self.data is not None:
            self.data.inputs, self.data.stations = await self._sources()
            self.async_set_updated_data(self.data)

    # ---- the WebSocket

    def start(self) -> None:
        if self._task is None:
            self._task = self.config_entry.async_create_background_task(self.hass, self._follow(), f"{DOMAIN} websocket")

    async def stop(self) -> None:
        """Close the live connection (cleanly, so nothing lingers), then end the task."""
        task, self._task = self._task, None
        if task is None:
            return
        self._stopping = True
        try:
            await self.client.close_live()
            await asyncio.wait_for(asyncio.shield(task), 2)
        except (asyncio.TimeoutError, asyncio.CancelledError, Exception):  # noqa: BLE001
            task.cancel()
            try:
                await task
            except (asyncio.CancelledError, Exception):  # noqa: BLE001
                pass
        finally:
            self._stopping = False

    async def _follow(self) -> None:
        delay = RECONNECT_MIN
        while True:
            try:
                await self.client.listen(self._on_event, self._on_connect)
                if self._stopping:
                    return
                delay = RECONNECT_MIN
            except HearthAuthError:
                self.config_entry.async_start_reauth(self.hass)
                return
            except HearthError as err:
                _LOGGER.debug("Hearth connection lost: %s", err)
            except asyncio.CancelledError:
                raise
            except Exception:  # noqa: BLE001
                _LOGGER.exception("Hearth connection failed")
            self.last_update_success = False
            self.async_update_listeners()
            await asyncio.sleep(delay)
            delay = min(delay * 2, RECONNECT_MAX)

    async def _on_connect(self) -> None:
        try:
            self.async_set_updated_data(await self._async_update_data())
        except UpdateFailed as err:
            _LOGGER.debug("Hearth: reading the state failed: %s", err)
        except ConfigEntryAuthFailed:
            self.config_entry.async_start_reauth(self.hass)

    async def _on_event(self, ev: dict[str, Any]) -> None:
        data = self.data
        if data is None:
            return
        kind = ev.get("type")
        if kind == "zone_changed":
            zone = ev["zone"]
            data.zones[zone["id"]] = zone
            # a zone's speakers carry their volume and mute: keep the speaker list current
            for o in zone.get("outputs", []):
                if o.get("id") in data.outputs:
                    data.outputs[o["id"]].update({k: o[k] for k in ("volume", "muted", "name") if k in o})
            data.positions_at[zone["id"]] = dt_util.utcnow()
            self._track_events(zone)
        elif kind == "zone_removed":
            data.zones.pop(ev.get("zone_id"), None)
            self._tracks.pop(ev.get("zone_id"), None)
        elif kind == "position":
            zone = data.zones.get(ev.get("zone_id"))
            if zone is None:
                return
            # positions arrive often: only a jump (seek) is worth a state update
            expected = self.position_now(zone)
            zone["position_ms"] = ev.get("position_ms", 0)
            data.positions_at[zone["id"]] = dt_util.utcnow()
            if expected is None or abs(expected - zone["position_ms"] / 1000) < 3:
                return
        elif kind == "outputs_changed":
            try:
                data.outputs = {o["id"]: o for o in await self.client.outputs()}
            except HearthError:
                return
        elif kind == "inputs_changed":
            data.inputs, _ = await self._sources()
        elif kind in ("scan_started", "scan_finished"):
            data.status["scanning"] = kind == "scan_started"
            if kind == "scan_finished":
                try:
                    data.status = await self.client.status()
                except HearthError:
                    pass
        elif kind == "drafts_changed":
            count = int(ev.get("count", 0))
            if count > data.drafts:
                self.hass.bus.async_fire(EVENT_DRAFT_ADDED, {"count": count, "server": self.server_id})
            data.drafts = count
        elif kind == "rips_changed":
            _, rips = await self._drafts_and_rips()
            for r in rips:
                rid, state = r.get("id", ""), r.get("state", "")
                if state == "done" and self._rip_states.get(rid) != "done":
                    job = r.get("job") or {}
                    self.hass.bus.async_fire(EVENT_RIP_FINISHED, {"drive": rid, "name": r.get("name"), "album": job.get("album"), "draft_id": job.get("draft_id"), "server": self.server_id})
                self._rip_states[rid] = state
            data.rips = rips
        elif kind == "meta_changed" or kind == "plays_changed":
            return
        else:
            return
        self.async_set_updated_data(data)

    @callback
    def _track_events(self, zone: dict[str, Any]) -> None:
        key = _track_key(zone)
        before = self._tracks.get(zone["id"])
        if key == before:
            return
        self._tracks[zone["id"]] = key
        base = {"zone": zone.get("name"), "zone_id": zone["id"], "home": zone.get("home"), "entity_id": self.entity_ids.get(zone.get("home", "")), "server": self.server_id}
        if before is not None:
            self.hass.bus.async_fire(EVENT_TRACK_ENDED, {**base, "title": before[2], "track_id": before[1]})
        if key is not None:
            np = zone.get("now_playing") or {}
            self.hass.bus.async_fire(
                EVENT_TRACK_STARTED,
                {**base, "title": np.get("title"), "artist": np.get("artist"), "album": np.get("album"), "track_id": np.get("track_id"), "source": np.get("source")},
            )

    def position_now(self, zone: dict[str, Any]) -> float | None:
        """Where a zone is now, in seconds (its last report plus the time since, when playing)."""
        at = self.data.positions_at.get(zone["id"]) if self.data else None
        if at is None:
            return None
        pos = zone.get("position_ms", 0) / 1000
        if zone.get("state") == "playing":
            pos += (dt_util.utcnow() - at).total_seconds()
        return pos
