"""Setting Hearth up: found on the network or entered by hand; linked (an admin approves it in
Hearth) or with a token. Reauth asks again when the token stops working."""

from __future__ import annotations

import asyncio
import logging
from typing import Any

import voluptuous as vol

from homeassistant.config_entries import SOURCE_REAUTH, ConfigFlow, ConfigFlowResult
from homeassistant.const import CONF_HOST, CONF_PORT, CONF_TOKEN
from homeassistant.helpers.aiohttp_client import async_get_clientsession
from homeassistant.helpers.service_info.zeroconf import ZeroconfServiceInfo

from .api import HearthAuthError, HearthClient, HearthError
from .const import APP_NAME, CONF_SSL, DEFAULT_PORT, DOMAIN

_LOGGER = logging.getLogger(__name__)

# how often to ask Hearth whether the link was approved, and for how long
POLL_SECONDS = 2.0
LINK_TIMEOUT = 600


class HearthConfigFlow(ConfigFlow, domain=DOMAIN):
    VERSION = 1

    def __init__(self) -> None:
        self._host = ""
        self._port = DEFAULT_PORT
        self._ssl = False
        self._status: dict[str, Any] = {}
        self._token: str | None = None
        self._link_task: asyncio.Task | None = None
        self._code = ""
        self._link_error = ""

    def _client(self, token: str | None = None) -> HearthClient:
        return HearthClient(async_get_clientsession(self.hass, verify_ssl=False), self._host, self._port, token, self._ssl)

    async def _read_status(self) -> str | None:
        """Reach the server; returns an error key, or None."""
        try:
            self._status = await self._client().status()
        except HearthError:
            return "cannot_connect"
        if not self._status.get("id"):
            return "not_hearth"
        return None

    # ---- found or entered

    async def async_step_user(self, user_input: dict[str, Any] | None = None) -> ConfigFlowResult:
        errors: dict[str, str] = {}
        if user_input is not None:
            self._host = user_input[CONF_HOST].strip()
            self._port = user_input[CONF_PORT]
            self._ssl = user_input.get(CONF_SSL, False)
            if not (err := await self._read_status()):
                await self.async_set_unique_id(self._status["id"])
                self._abort_if_unique_id_configured(updates={CONF_HOST: self._host, CONF_PORT: self._port, CONF_SSL: self._ssl})
                return await self._ask_login()
            errors["base"] = err
        schema = vol.Schema(
            {
                vol.Required(CONF_HOST, default=self._host): str,
                vol.Required(CONF_PORT, default=self._port): int,
                vol.Optional(CONF_SSL, default=self._ssl): bool,
            }
        )
        return self.async_show_form(step_id="user", data_schema=schema, errors=errors)

    async def async_step_zeroconf(self, discovery_info: ZeroconfServiceInfo) -> ConfigFlowResult:
        server_id = discovery_info.properties.get("id")
        if not server_id:
            return self.async_abort(reason="not_hearth")
        self._host = str(discovery_info.ip_address)
        self._port = discovery_info.port or DEFAULT_PORT
        await self.async_set_unique_id(server_id)
        self._abort_if_unique_id_configured(updates={CONF_HOST: self._host, CONF_PORT: self._port})
        name = discovery_info.name.split("._hearth")[0]
        self.context["title_placeholders"] = {"name": name}
        return await self.async_step_zeroconf_confirm()

    async def async_step_zeroconf_confirm(self, user_input: dict[str, Any] | None = None) -> ConfigFlowResult:
        if user_input is None:
            return self.async_show_form(step_id="zeroconf_confirm", description_placeholders=self.context.get("title_placeholders", {"name": "Hearth"}))
        if err := await self._read_status():
            return self.async_abort(reason=err)
        return await self._ask_login()

    async def _ask_login(self) -> ConfigFlowResult:
        """With users: link or a token; with only an access key: the key; open: nothing."""
        if self._status.get("users"):
            return await self.async_step_login()
        if self._status.get("auth"):
            return await self.async_step_token()
        return await self._finish()

    async def async_step_login(self, user_input: dict[str, Any] | None = None) -> ConfigFlowResult:
        return self.async_show_menu(step_id="login", menu_options=["link", "token"])

    # ---- linking: Hearth's admin approves

    async def async_step_link(self, user_input: dict[str, Any] | None = None) -> ConfigFlowResult:
        if self._link_task is None:
            try:
                ask = await self._client().link_ask(APP_NAME, self.hass.config.location_name or "")
            except HearthError as err:
                _LOGGER.debug("link request refused: %s", err)
                self._link_error = str(err)
                return self.async_show_progress_done(next_step_id="link_failed")
            self._code = ask["code"]
            self._link_task = self.hass.async_create_task(self._wait_for_approval(ask["id"], ask["poll"]))
        if not self._link_task.done():
            return self.async_show_progress(
                step_id="link",
                progress_action="approve",
                description_placeholders={"code": self._code},
                progress_task=self._link_task,
            )
        return self.async_show_progress_done(next_step_id="link_done" if self._token else "link_failed")

    async def _wait_for_approval(self, link_id: str, secret: str) -> None:
        client = self._client()
        loop = asyncio.get_running_loop()
        end = loop.time() + LINK_TIMEOUT
        while loop.time() < end:
            await asyncio.sleep(POLL_SECONDS)
            try:
                r = await client.link_poll(link_id, secret)
            except HearthError:
                continue
            if r.get("state") == "approved":
                self._token = r["token"]
                return
            if r.get("state") in ("denied", "expired"):
                self._link_error = r["state"]
                return
        self._link_error = "expired"

    async def async_step_link_done(self, user_input: dict[str, Any] | None = None) -> ConfigFlowResult:
        return await self._finish()

    async def async_step_link_failed(self, user_input: dict[str, Any] | None = None) -> ConfigFlowResult:
        reason = "link_denied" if self._link_error == "denied" else "link_expired" if self._link_error == "expired" else "link_refused"
        return self.async_abort(reason=reason, description_placeholders={"error": self._link_error})

    # ---- a token (or the access key)

    async def async_step_token(self, user_input: dict[str, Any] | None = None) -> ConfigFlowResult:
        errors: dict[str, str] = {}
        if user_input is not None:
            token = user_input[CONF_TOKEN].strip()
            try:
                if await self._client(token).logged_in():
                    self._token = token
                    return await self._finish()
                errors["base"] = "invalid_auth"
            except HearthAuthError:
                errors["base"] = "invalid_auth"
            except HearthError:
                errors["base"] = "cannot_connect"
        return self.async_show_form(
            step_id="token",
            data_schema=vol.Schema({vol.Required(CONF_TOKEN): str}),
            errors=errors,
            description_placeholders={"kind": "API token" if self._status.get("users") else "access key"},
        )

    async def _finish(self) -> ConfigFlowResult:
        data = {CONF_HOST: self._host, CONF_PORT: self._port, CONF_SSL: self._ssl, CONF_TOKEN: self._token}
        if self.source == SOURCE_REAUTH:
            return self.async_update_reload_and_abort(self._get_reauth_entry(), data_updates={CONF_TOKEN: self._token})
        return self.async_create_entry(title=self._status.get("server_name") or "Hearth", data=data)

    # ---- the token stopped working

    async def async_step_reauth(self, entry_data: dict[str, Any]) -> ConfigFlowResult:
        self._host = entry_data[CONF_HOST]
        self._port = entry_data[CONF_PORT]
        self._ssl = entry_data.get(CONF_SSL, False)
        return await self.async_step_reauth_confirm()

    async def async_step_reauth_confirm(self, user_input: dict[str, Any] | None = None) -> ConfigFlowResult:
        if user_input is None:
            return self.async_show_form(step_id="reauth_confirm")
        if err := await self._read_status():
            return self.async_abort(reason=err)
        return await self._ask_login()
