"""The Hearth integration: Hearth's zones as media players, its library in the media browser."""

from __future__ import annotations

from dataclasses import dataclass

from homeassistant.config_entries import ConfigEntry
from homeassistant.const import CONF_HOST, CONF_PORT, CONF_TOKEN, Platform
from homeassistant.core import HomeAssistant
from homeassistant.helpers import device_registry as dr
from homeassistant.helpers import config_validation as cv
from homeassistant.helpers.aiohttp_client import async_get_clientsession
from homeassistant.helpers.typing import ConfigType

from .api import HearthClient
from .const import CONF_SSL, DOMAIN
from .coordinator import HearthCoordinator
from .services import async_setup_services

CONFIG_SCHEMA = cv.config_entry_only_config_schema(DOMAIN)

PLATFORMS = [Platform.MEDIA_PLAYER, Platform.SENSOR, Platform.BINARY_SENSOR, Platform.SWITCH]


@dataclass
class HearthRuntime:
    client: HearthClient
    coordinator: HearthCoordinator


type HearthConfigEntry = ConfigEntry[HearthRuntime]


async def async_setup_entry(hass: HomeAssistant, entry: HearthConfigEntry) -> bool:
    client = HearthClient(
        async_get_clientsession(hass, verify_ssl=False),
        entry.data[CONF_HOST],
        entry.data[CONF_PORT],
        entry.data.get(CONF_TOKEN),
        entry.data.get(CONF_SSL, False),
    )
    coordinator = HearthCoordinator(hass, entry, client)
    await coordinator.async_config_entry_first_refresh()
    entry.runtime_data = HearthRuntime(client, coordinator)
    # the server's device first: speakers and sensors hang off it
    from .media_player import server_device  # noqa: PLC0415 (the platform imports this module)

    dr.async_get(hass).async_get_or_create(config_entry_id=entry.entry_id, **server_device(coordinator))
    await hass.config_entries.async_forward_entry_setups(entry, PLATFORMS)
    coordinator.start()
    return True


async def async_setup(hass: HomeAssistant, config: ConfigType) -> bool:
    async_setup_services(hass)
    return True


async def async_unload_entry(hass: HomeAssistant, entry: HearthConfigEntry) -> bool:
    await entry.runtime_data.coordinator.stop()
    return await hass.config_entries.async_unload_platforms(entry, PLATFORMS)
