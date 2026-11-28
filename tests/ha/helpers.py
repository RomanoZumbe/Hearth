"""Helpers: talk to the test Hearth server directly, set the integration up, wait for states."""

from __future__ import annotations

import asyncio
import json
import urllib.error
import urllib.request
from typing import Any

from homeassistant.const import CONF_HOST, CONF_PORT, CONF_TOKEN
from homeassistant.core import HomeAssistant
from pytest_homeassistant_custom_component.common import MockConfigEntry

from conftest import HOST, PORT
from custom_components.hearth.const import CONF_SSL, DOMAIN

BASE = f"http://{HOST}:{PORT}"


def _call(path: str, method: str = "GET", body: Any = None, cookie: str | None = None, token: str | None = None) -> tuple[int, Any, Any]:
    headers = {"content-type": "application/json"}
    if cookie:
        headers["cookie"] = cookie
    if token:
        headers["authorization"] = f"Bearer {token}"
    req = urllib.request.Request(BASE + path, data=json.dumps(body).encode() if body is not None else None, method=method, headers=headers)
    try:
        with urllib.request.urlopen(req, timeout=15) as res:
            text = res.read()
            return res.status, json.loads(text) if text else None, res.headers
    except urllib.error.HTTPError as err:
        text = err.read()
        try:
            return err.code, json.loads(text) if text else None, err.headers
        except json.JSONDecodeError:
            return err.code, None, err.headers


async def hearth(hass: HomeAssistant, path: str, method: str = "GET", body: Any = None, cookie: str | None = None, token: str | None = None) -> tuple[int, Any, Any]:
    """A direct API call (in a worker thread: Home Assistant forbids blocking I/O in its loop)."""
    return await hass.async_add_executor_job(lambda: _call(path, method, body, cookie, token))


async def server_id(hass: HomeAssistant) -> str:
    return (await hearth(hass, "/api/status"))[1]["id"]


async def setup_entry(hass: HomeAssistant, token: str | None = None) -> MockConfigEntry:
    entry = MockConfigEntry(domain=DOMAIN, unique_id=await server_id(hass), title="Hearth", data={CONF_HOST: HOST, CONF_PORT: PORT, CONF_SSL: False, CONF_TOKEN: token})
    entry.add_to_hass(hass)
    assert await hass.config_entries.async_setup(entry.entry_id)
    await hass.async_block_till_done()
    return entry


async def quiet(hass: HomeAssistant, cookie: str | None = None) -> None:
    """Every zone stopped, with an empty queue (what earlier tests left playing)."""
    for z in (await hearth(hass, "/api/zones", cookie=cookie))[1]:
        await hearth(hass, f"/api/zones/{z['id']}/control", "POST", {"action": "stop"}, cookie=cookie)
        await hearth(hass, f"/api/zones/{z['id']}/queue", "DELETE", cookie=cookie)


async def until(cond, timeout: float = 8.0, step: float = 0.1):
    """Wait for a condition that depends on Hearth pushing a change."""
    end = asyncio.get_running_loop().time() + timeout
    while True:
        v = cond()
        if asyncio.iscoroutine(v):
            v = await v
        if v or asyncio.get_running_loop().time() > end:
            return v
        await asyncio.sleep(step)
