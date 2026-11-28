"""Party mode of the zone a speaker is in (requests instead of straight into the queue)."""

from __future__ import annotations

from typing import Any

from homeassistant.components.switch import SwitchEntity
from homeassistant.core import HomeAssistant, callback
from homeassistant.exceptions import HomeAssistantError
from homeassistant.helpers.entity_platform import AddEntitiesCallback
from homeassistant.helpers.update_coordinator import CoordinatorEntity

from . import HearthConfigEntry
from .api import HearthError
from .coordinator import HearthCoordinator
from .media_player import speaker_device


async def async_setup_entry(hass: HomeAssistant, entry: HearthConfigEntry, add: AddEntitiesCallback) -> None:
    coordinator = entry.runtime_data.coordinator
    known: set[str] = set()

    @callback
    def new_speakers() -> None:
        fresh = [oid for oid in coordinator.data.outputs if oid not in known]
        if fresh:
            known.update(fresh)
            add(PartySwitch(coordinator, oid) for oid in fresh)

    new_speakers()
    entry.async_on_unload(coordinator.async_add_listener(new_speakers))


class PartySwitch(CoordinatorEntity[HearthCoordinator], SwitchEntity):
    _attr_has_entity_name = True
    _attr_translation_key = "party_mode"

    def __init__(self, coordinator: HearthCoordinator, output_id: str) -> None:
        super().__init__(coordinator)
        self.output_id = output_id
        self._attr_unique_id = f"{coordinator.server_id}-{output_id}-party"
        self._attr_device_info = speaker_device(coordinator, output_id)

    @property
    def _zone(self) -> dict[str, Any] | None:
        return self.coordinator.data.zone_of(self.output_id)

    @property
    def available(self) -> bool:
        return super().available and self._zone is not None

    @property
    def is_on(self) -> bool:
        zone = self._zone
        return bool(zone and zone.get("party") is not None)

    async def _set(self, on: bool) -> None:
        zone = self._zone
        if zone is None:
            raise HomeAssistantError("this speaker isn't in a zone")
        try:
            await self.coordinator.client.party(zone["id"], on)
        except HearthError as err:
            raise HomeAssistantError(f"Hearth: {err}") from err

    async def async_turn_on(self, **kwargs: Any) -> None:
        await self._set(True)

    async def async_turn_off(self, **kwargs: Any) -> None:
        await self._set(False)
