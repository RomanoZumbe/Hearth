"""Hearth's library size, drafts waiting in Review, and its CD drives."""

from __future__ import annotations

from typing import Any

from homeassistant.components.sensor import SensorEntity, SensorStateClass
from homeassistant.core import HomeAssistant, callback
from homeassistant.helpers.entity_platform import AddEntitiesCallback
from homeassistant.helpers.update_coordinator import CoordinatorEntity

from . import HearthConfigEntry
from .coordinator import HearthCoordinator
from .media_player import server_device


async def async_setup_entry(hass: HomeAssistant, entry: HearthConfigEntry, add: AddEntitiesCallback) -> None:
    coordinator = entry.runtime_data.coordinator
    add([LibrarySensor(coordinator), ReviewSensor(coordinator)])
    known: set[str] = set()

    @callback
    def new_drives() -> None:
        fresh = [d["id"] for d in coordinator.data.rips if d.get("id") and d["id"] not in known]
        if fresh:
            known.update(fresh)
            add(DriveSensor(coordinator, d) for d in fresh)

    new_drives()
    entry.async_on_unload(coordinator.async_add_listener(new_drives))


class _Base(CoordinatorEntity[HearthCoordinator], SensorEntity):
    _attr_has_entity_name = True

    def __init__(self, coordinator: HearthCoordinator, key: str) -> None:
        super().__init__(coordinator)
        self._attr_unique_id = f"{coordinator.server_id}-{key}"
        self._attr_translation_key = key.split("-")[0]
        self._attr_device_info = server_device(coordinator)


class LibrarySensor(_Base):
    """Tracks in the library (albums, artists and length as attributes)."""

    _attr_state_class = SensorStateClass.MEASUREMENT
    _attr_native_unit_of_measurement = "tracks"

    def __init__(self, coordinator: HearthCoordinator) -> None:
        super().__init__(coordinator, "library")

    @property
    def native_value(self) -> int | None:
        lib = self.coordinator.data.status.get("library") or {}
        return lib.get("tracks")

    @property
    def extra_state_attributes(self) -> dict[str, Any]:
        lib = self.coordinator.data.status.get("library") or {}
        return {"albums": lib.get("albums"), "artists": lib.get("artists"), "hours": round((lib.get("duration_ms") or 0) / 3_600_000, 1)}


class ReviewSensor(_Base):
    """Drafts (recordings, CD rips) waiting in Review."""

    _attr_native_unit_of_measurement = "drafts"

    def __init__(self, coordinator: HearthCoordinator) -> None:
        super().__init__(coordinator, "review")

    @property
    def native_value(self) -> int:
        return self.coordinator.data.drafts


class DriveSensor(_Base):
    """A CD drive: idle, reading, ripping, done, error; progress while ripping."""

    def __init__(self, coordinator: HearthCoordinator, drive_id: str) -> None:
        super().__init__(coordinator, f"drive-{drive_id}")
        self.drive_id = drive_id
        drive = self._drive or {}
        self._attr_translation_placeholders = {"name": drive.get("name") or drive_id}

    @property
    def _drive(self) -> dict[str, Any] | None:
        return next((d for d in self.coordinator.data.rips if d.get("id") == self.drive_id), None)

    @property
    def available(self) -> bool:
        return super().available and self._drive is not None

    @property
    def native_value(self) -> str | None:
        d = self._drive
        return d.get("state") if d else None

    @property
    def extra_state_attributes(self) -> dict[str, Any]:
        d = self._drive or {}
        job = d.get("job") or {}
        return {
            "disc": d.get("disc"),
            "album": job.get("album"),
            "track": job.get("track"),
            "tracks": job.get("tracks"),
            "progress": round(job["fraction"] * 100) if "fraction" in job else None,
            "message": d.get("message"),
        }
