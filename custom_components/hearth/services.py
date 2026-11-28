"""Hearth's services: play a search, party mode, save and restore a zone (for automations)."""

from __future__ import annotations

import voluptuous as vol

from homeassistant.components.media_player import DOMAIN as MEDIA_PLAYER_DOMAIN, MediaPlayerEnqueue
from homeassistant.core import HomeAssistant, callback
from homeassistant.helpers import config_validation as cv
from homeassistant.helpers.service import async_register_platform_entity_service

from .const import DOMAIN, SERVICE_PLAY_SEARCH, SERVICE_RESTORE, SERVICE_SET_PARTY_MODE, SERVICE_SNAPSHOT


@callback
def async_setup_services(hass: HomeAssistant) -> None:
    """Registered once (from async_setup); they act on Hearth's media players."""
    async_register_platform_entity_service(
        hass,
        DOMAIN,
        SERVICE_PLAY_SEARCH,
        entity_domain=MEDIA_PLAYER_DOMAIN,
        schema={
            vol.Required("query"): cv.string,
            vol.Optional("enqueue", default=MediaPlayerEnqueue.REPLACE): vol.Coerce(MediaPlayerEnqueue),
        },
        func="async_play_search",
    )
    async_register_platform_entity_service(
        hass,
        DOMAIN,
        SERVICE_SET_PARTY_MODE,
        entity_domain=MEDIA_PLAYER_DOMAIN,
        schema={vol.Required("enabled"): cv.boolean},
        func="async_set_party_mode",
    )
    async_register_platform_entity_service(hass, DOMAIN, SERVICE_SNAPSHOT, entity_domain=MEDIA_PLAYER_DOMAIN, schema=None, func="async_snapshot")
    async_register_platform_entity_service(hass, DOMAIN, SERVICE_RESTORE, entity_domain=MEDIA_PLAYER_DOMAIN, schema=None, func="async_restore")
