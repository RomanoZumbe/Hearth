"""A small client for Hearth's REST API and its live WebSocket."""

from __future__ import annotations

import asyncio
import json
import logging
from collections.abc import Awaitable, Callable
from typing import Any

import aiohttp

_LOGGER = logging.getLogger(__name__)


class HearthError(Exception):
    """Hearth answered with an error, or couldn't be reached."""


class HearthAuthError(HearthError):
    """The token was refused (revoked, or a wrong key)."""


class HearthClient:
    """Talks to one Hearth server."""

    def __init__(self, session: aiohttp.ClientSession, host: str, port: int, token: str | None = None, ssl: bool = False) -> None:
        self._session = session
        self.host = host
        self.port = port
        self.token = token or None
        self.ssl = ssl

    @property
    def base(self) -> str:
        scheme = "https" if self.ssl else "http"
        host = f"[{self.host}]" if ":" in self.host else self.host
        return f"{scheme}://{host}:{self.port}"

    def _headers(self) -> dict[str, str]:
        return {"Authorization": f"Bearer {self.token}"} if self.token else {}

    async def request(self, method: str, path: str, body: Any = None, params: dict[str, Any] | None = None) -> Any:
        """One API call; returns the decoded JSON (or None for an empty answer)."""
        try:
            async with self._session.request(
                method,
                f"{self.base}{path}",
                json=body,
                params=params,
                headers=self._headers(),
                ssl=False if self.ssl else True,
                timeout=aiohttp.ClientTimeout(total=20),
            ) as resp:
                text = await resp.text()
                data = json.loads(text) if text else None
                if resp.status == 401:
                    raise HearthAuthError((data or {}).get("error", "unauthorized"))
                if resp.status >= 400:
                    raise HearthError((data or {}).get("error", f"HTTP {resp.status}") if isinstance(data, dict) else f"HTTP {resp.status}")
                return data
        except (aiohttp.ClientError, asyncio.TimeoutError, json.JSONDecodeError) as err:
            raise HearthError(str(err) or type(err).__name__) from err

    async def get_bytes(self, path: str) -> tuple[bytes, str] | None:
        """An image (cover art) with its content type, or None."""
        url = path if path.startswith(("http://", "https://")) else f"{self.base}{path}"
        headers = self._headers() if url.startswith(self.base) else {}
        try:
            async with self._session.get(url, headers=headers, ssl=False if self.ssl else True, timeout=aiohttp.ClientTimeout(total=20)) as resp:
                if resp.status != 200:
                    return None
                return await resp.read(), resp.headers.get("Content-Type", "image/jpeg")
        except (aiohttp.ClientError, asyncio.TimeoutError):
            return None

    # ---- status and linking

    async def status(self) -> dict[str, Any]:
        return await self.request("GET", "/api/status")

    async def me(self) -> dict[str, Any]:
        return await self.request("GET", "/api/me")

    async def logged_in(self) -> bool:
        """Whether Hearth knows this token (or key). Without one, a server with guests on still
        answers from the home network, as a guest: that doesn't count."""
        try:
            who = (await self.me()).get("who") or {}
        except HearthAuthError:
            return False
        return who.get("kind") in ("user", "device", "key", "open")

    async def link_ask(self, app: str, name: str) -> dict[str, Any]:
        return await self.request("POST", "/api/links", {"app": app, "name": name})

    async def link_poll(self, link_id: str, secret: str) -> dict[str, Any]:
        return await self.request("GET", f"/api/links/{link_id}", params={"poll": secret})

    # ---- zones and speakers

    async def zones(self) -> list[dict[str, Any]]:
        return await self.request("GET", "/api/zones")

    async def outputs(self) -> list[dict[str, Any]]:
        return await self.request("GET", "/api/outputs")

    async def control(self, zone: str, action: str, **args: Any) -> None:
        await self.request("POST", f"/api/zones/{zone}/control", {"action": action, **args})

    async def output_volume(self, output: str, volume: int | None = None, muted: bool | None = None, delta: int | None = None) -> None:
        body: dict[str, Any] = {}
        if volume is not None:
            body["volume"] = volume
        if muted is not None:
            body["muted"] = muted
        if delta is not None:
            body["delta"] = delta
        await self.request("POST", f"/api/outputs/{output}/volume", body)

    async def queue(self, zone: str, mode: str = "replace", **what: Any) -> Any:
        return await self.request("POST", f"/api/zones/{zone}/queue", {"mode": mode, **what})

    async def clear(self, zone: str) -> None:
        await self.request("DELETE", f"/api/zones/{zone}/queue")

    async def play_url(self, zone: str, url: str, mode: str = "replace", title: str | None = None) -> None:
        body: dict[str, Any] = {"url": url, "mode": mode}
        if title:
            body["title"] = title
        await self.request("POST", f"/api/zones/{zone}/url", body)

    async def announce(self, zone: str, url: str, volume: int | None = None) -> dict[str, Any]:
        """Play an announcement (TTS, a chime) on top of the zone's music or alone."""
        body: dict[str, Any] = {"url": url}
        if volume is not None:
            body["volume"] = volume
        return await self.request("POST", f"/api/zones/{zone}/announce", body)

    async def play_input(self, zone: str, input_id: str) -> None:
        await self.request("POST", f"/api/zones/{zone}/input", {"id": input_id})

    async def play_radio(self, zone: str, station: dict[str, Any]) -> None:
        await self.request("POST", f"/api/zones/{zone}/radio", station)

    async def group(self, zone: str, outputs: list[str]) -> None:
        await self.request("POST", f"/api/zones/{zone}/group", {"outputs": outputs})

    async def split(self, zone: str, output: str) -> None:
        await self.request("POST", f"/api/zones/{zone}/split", {"output": output})

    async def snapshot(self, zone: str) -> None:
        await self.request("POST", f"/api/zones/{zone}/snapshot")

    async def restore(self, zone: str) -> None:
        await self.request("POST", f"/api/zones/{zone}/restore")

    async def party(self, zone: str, enabled: bool) -> None:
        await self.request("PUT", f"/api/zones/{zone}/party", {"on": enabled})

    # ---- library

    async def get(self, path: str, **params: Any) -> Any:
        return await self.request("GET", path, params=params or None)

    # ---- live events

    async def listen(self, on_event: Callable[[dict[str, Any]], Awaitable[None] | None], on_connect: Callable[[], Awaitable[None]]) -> None:
        """Follow `/api/ws` until the connection drops (the caller reconnects)."""
        scheme = "wss" if self.ssl else "ws"
        host = f"[{self.host}]" if ":" in self.host else self.host
        url = f"{scheme}://{host}:{self.port}/api/ws"
        keepalive: asyncio.Task | None = None
        try:
            # our own keepalive instead of aiohttp's heartbeat, whose timer can outlive a close
            async with self._session.ws_connect(url, headers=self._headers(), ssl=False if self.ssl else True) as ws:
                self._ws = ws
                keepalive = asyncio.get_running_loop().create_task(self._keepalive(ws))
                await on_connect()
                async for msg in ws:
                    if msg.type == aiohttp.WSMsgType.TEXT:
                        try:
                            event = json.loads(msg.data)
                        except json.JSONDecodeError:
                            continue
                        res = on_event(event)
                        if asyncio.iscoroutine(res):
                            await res
                    elif msg.type in (aiohttp.WSMsgType.CLOSED, aiohttp.WSMsgType.ERROR):
                        break
        except aiohttp.WSServerHandshakeError as err:
            if err.status == 401:
                raise HearthAuthError("unauthorized") from err
            raise HearthError(str(err)) from err
        except (aiohttp.ClientError, asyncio.TimeoutError) as err:
            raise HearthError(str(err) or type(err).__name__) from err
        finally:
            self._ws = None
            if keepalive is not None:
                keepalive.cancel()
                try:
                    await keepalive
                except (asyncio.CancelledError, Exception):  # noqa: BLE001
                    pass

    @staticmethod
    async def _keepalive(ws: aiohttp.ClientWebSocketResponse, every: float = 30) -> None:
        """A ping now and then: a connection that died without a word is noticed (and the
        caller reconnects)."""
        while not ws.closed:
            await asyncio.sleep(every)
            try:
                await asyncio.wait_for(ws.ping(), 10)
            except (aiohttp.ClientError, asyncio.TimeoutError, ConnectionError, RuntimeError):
                await ws.close()
                return

    async def close_live(self) -> None:
        """End the live connection cleanly (listen() then returns)."""
        ws = getattr(self, "_ws", None)
        if ws is not None and not ws.closed:
            await ws.close()
