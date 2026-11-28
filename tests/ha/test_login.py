"""Phase 2: logging in to a Hearth server with users. Linking (Hearth's admin approves it, the
code shown on both sides), denied links, an API token (a wrong one refused), a token that stops
working (reauth), and a login that fails at startup."""

from __future__ import annotations

from homeassistant import config_entries
from homeassistant.config_entries import ConfigEntryState
from homeassistant.const import CONF_HOST, CONF_PORT, CONF_TOKEN
from homeassistant.core import HomeAssistant
from homeassistant.data_entry_flow import FlowResultType

from conftest import HOST, PORT
from custom_components.hearth.const import CONF_SSL, DOMAIN
from helpers import hearth, setup_entry, until


async def admin(hass: HomeAssistant) -> str:
    """The admin's session cookie (the first test makes the admin)."""
    code, _, h = await hearth(hass, "/api/setup", "POST", {"name": "Admin", "password": "admin-pass-1"})
    if code >= 400:
        code, _, h = await hearth(hass, "/api/login", "POST", {"name": "Admin", "password": "admin-pass-1"})
    return h.get("set-cookie").split(";")[0]


async def start(hass: HomeAssistant) -> dict:
    result = await hass.config_entries.flow.async_init(DOMAIN, context={"source": config_entries.SOURCE_USER})
    return await hass.config_entries.flow.async_configure(result["flow_id"], {CONF_HOST: HOST, CONF_PORT: PORT, CONF_SSL: False})


async def pending(hass: HomeAssistant, cookie: str) -> list[dict]:
    return (await hearth(hass, "/api/links", cookie=cookie))[1]["pending"]


async def test_link(hass: HomeAssistant) -> None:
    cookie = await admin(hass)
    hass.config.location_name = "Test Home"
    menu = await start(hass)
    assert menu["type"] is FlowResultType.MENU and menu["menu_options"] == ["link", "token"]
    prog = await hass.config_entries.flow.async_configure(menu["flow_id"], {"next_step_id": "link"})
    assert prog["type"] is FlowResultType.SHOW_PROGRESS and prog["progress_action"] == "approve"
    code = prog["description_placeholders"]["code"]
    waiting = await until(lambda: pending(hass, cookie))
    assert [(p["app"], p["name"], p["code"]) for p in waiting] == [("Home Assistant", "Test Home", code)]
    assert (await hearth(hass, f"/api/links/{waiting[0]['id']}/approve", "POST", {}, cookie=cookie))[0] == 200
    await hass.async_block_till_done()
    done = await hass.config_entries.flow.async_configure(prog["flow_id"])
    assert done["type"] is FlowResultType.CREATE_ENTRY, done
    token = done["data"][CONF_TOKEN]
    assert token and (await hearth(hass, "/api/zones", token=token))[0] == 200
    linked = (await hearth(hass, "/api/links", cookie=cookie))[1]["linked"]
    assert [(l["label"], l["user"]) for l in linked] == [("Home Assistant (Test Home)", "Admin")]
    await hass.async_block_till_done()
    entry = done["result"]
    assert entry.state is ConfigEntryState.LOADED
    assert any(s.entity_id.startswith("media_player.") for s in hass.states.async_all("media_player"))
    await hass.config_entries.async_unload(entry.entry_id)
    await hearth(hass, f"/api/linked/{linked[0]['id']}", "DELETE", cookie=cookie)


async def test_link_denied(hass: HomeAssistant) -> None:
    cookie = await admin(hass)
    menu = await start(hass)
    prog = await hass.config_entries.flow.async_configure(menu["flow_id"], {"next_step_id": "link"})
    waiting = await until(lambda: pending(hass, cookie))
    await hearth(hass, f"/api/links/{waiting[0]['id']}", "DELETE", cookie=cookie)
    await hass.async_block_till_done()
    done = await hass.config_entries.flow.async_configure(prog["flow_id"])
    assert done["type"] is FlowResultType.ABORT and done["reason"] == "link_denied"


async def test_token(hass: HomeAssistant) -> None:
    cookie = await admin(hass)
    token = (await hearth(hass, "/api/me/tokens", "POST", {"label": "HA test"}, cookie=cookie))[1]["token"]
    menu = await start(hass)
    form = await hass.config_entries.flow.async_configure(menu["flow_id"], {"next_step_id": "token"})
    assert form["type"] is FlowResultType.FORM and form["step_id"] == "token"
    bad = await hass.config_entries.flow.async_configure(form["flow_id"], {CONF_TOKEN: "not-a-token"})
    assert bad["type"] is FlowResultType.FORM and bad["errors"] == {"base": "invalid_auth"}
    done = await hass.config_entries.flow.async_configure(form["flow_id"], {CONF_TOKEN: token})
    assert done["type"] is FlowResultType.CREATE_ENTRY and done["data"][CONF_TOKEN] == token
    await hass.async_block_till_done()
    await hass.config_entries.async_unload(done["result"].entry_id)


async def test_reauth(hass: HomeAssistant) -> None:
    """The token is revoked in Hearth: Home Assistant asks to log in again, and the entry
    carries on with the new token."""
    cookie = await admin(hass)
    old = (await hearth(hass, "/api/me/tokens", "POST", {"label": "HA old"}, cookie=cookie))[1]["token"]
    entry = await setup_entry(hass, old)
    assert entry.state is ConfigEntryState.LOADED
    sessions = (await hearth(hass, "/api/me/sessions", cookie=cookie))[1]
    sid = next(s["id"] for s in sessions if s["label"] == "HA old")
    await hearth(hass, f"/api/me/sessions/{sid}", "DELETE", cookie=cookie)
    await entry.runtime_data.coordinator.async_refresh()
    await hass.async_block_till_done()
    flows = [f for f in hass.config_entries.flow.async_progress() if f["context"]["source"] == config_entries.SOURCE_REAUTH]
    assert len(flows) == 1
    form = await hass.config_entries.flow.async_configure(flows[0]["flow_id"], {})
    assert form["type"] is FlowResultType.MENU
    form = await hass.config_entries.flow.async_configure(form["flow_id"], {"next_step_id": "token"})
    new = (await hearth(hass, "/api/me/tokens", "POST", {"label": "HA new"}, cookie=cookie))[1]["token"]
    done = await hass.config_entries.flow.async_configure(form["flow_id"], {CONF_TOKEN: new})
    assert done["type"] is FlowResultType.ABORT and done["reason"] == "reauth_successful"
    await hass.async_block_till_done()
    assert entry.data[CONF_TOKEN] == new
    # reloaded with the new token (not just still loaded from before)
    assert await until(lambda: entry.state is ConfigEntryState.LOADED and entry.runtime_data.client.token == new)
    await hass.async_block_till_done()
    await hass.config_entries.async_unload(entry.entry_id)
    await hass.async_block_till_done()


async def test_refused_at_startup(hass: HomeAssistant) -> None:
    await admin(hass)
    entry = await setup_entry_unchecked(hass, "revoked-or-wrong")
    assert entry.state is ConfigEntryState.SETUP_ERROR
    assert any(f["context"]["source"] == config_entries.SOURCE_REAUTH for f in hass.config_entries.flow.async_progress())


async def setup_entry_unchecked(hass: HomeAssistant, token: str):
    from pytest_homeassistant_custom_component.common import MockConfigEntry

    from helpers import server_id

    entry = MockConfigEntry(domain=DOMAIN, unique_id=await server_id(hass), data={CONF_HOST: HOST, CONF_PORT: PORT, CONF_SSL: False, CONF_TOKEN: token})
    entry.add_to_hass(hass)
    await hass.config_entries.async_setup(entry.entry_id)
    await hass.async_block_till_done()
    return entry
