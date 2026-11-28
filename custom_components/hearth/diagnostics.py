"""Diagnostics: the server's state as the integration sees it, without the token."""

from __future__ import annotations

from typing import Any

from homeassistant.components.diagnostics import async_redact_data
from homeassistant.const import CONF_TOKEN
from homeassistant.core import HomeAssistant

from . import HearthConfigEntry

REDACT = {CONF_TOKEN, "token", "added_by_name", "stream_url"}


async def async_get_config_entry_diagnostics(hass: HomeAssistant, entry: HearthConfigEntry) -> dict[str, Any]:
    data = entry.runtime_data.coordinator.data
    return {
        "entry": async_redact_data(dict(entry.data), REDACT),
        "status": data.status if data else None,
        "zones": async_redact_data(list(data.zones.values()), REDACT) if data else None,
        "outputs": list(data.outputs.values()) if data else None,
        "drafts": data.drafts if data else None,
        "drives": data.rips if data else None,
        "inputs": [i.get("name") for i in data.inputs] if data else None,
    }
