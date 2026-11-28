"""Fixtures for the Home Assistant integration's tests."""

import os
from urllib.parse import urlparse

import pytest

pytest_plugins = "pytest_homeassistant_custom_component"

URL = urlparse(os.environ.get("HEARTH_URL", "http://127.0.0.1:9350"))
HOST, PORT = URL.hostname, URL.port


@pytest.fixture(autouse=True)
def auto_enable_custom_integrations(enable_custom_integrations):
    """Load custom_components/hearth from the repository."""
    yield


@pytest.fixture(autouse=True)
def allow_hearth(socket_enabled):
    """These tests talk to a real (test) Hearth server on this machine."""
    yield


@pytest.fixture(autouse=True)
def fast_link_polling(monkeypatch):
    """Ask Hearth whether a link was approved often, not every two seconds."""
    from custom_components.hearth import config_flow

    monkeypatch.setattr(config_flow, "POLL_SECONDS", 0.1)
