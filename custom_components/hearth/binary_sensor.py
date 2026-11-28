"""Whether Hearth is scanning its library."""

from __future__ import annotations

from homeassistant.components.binary_sensor import BinarySensorEntity
from homeassistant.core import HomeAssistant
from homeassistant.helpers.entity_platform import AddEntitiesCallback
from homeassistant.helpers.update_coordinator import CoordinatorEntity

from . import HearthConfigEntry
from .coordinator import HearthCoordinator
from .media_player import server_device


async def async_setup_entry(hass: HomeAssistant, entry: HearthConfigEntry, add: AddEntitiesCallback) -> None:
    add([ScanningSensor(entry.runtime_data.coordinator)])


class ScanningSensor(CoordinatorEntity[HearthCoordinator], BinarySensorEntity):
    _attr_has_entity_name = True
    _attr_translation_key = "scanning"

    def __init__(self, coordinator: HearthCoordinator) -> None:
        super().__init__(coordinator)
        self._attr_unique_id = f"{coordinator.server_id}-scanning"
        self._attr_device_info = server_device(coordinator)

    @property
    def is_on(self) -> bool:
        return bool(self.coordinator.data.status.get("scanning"))
