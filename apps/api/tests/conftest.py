"""Shared pytest fixtures for the FastAPI inbound adapter test suite.

These fixtures are intentionally small and idempotent so that the property
tests (BOLA, JWT auth, monetary passthrough, WS routing) and unit tests can all
share the same JWT signing-secret setup without stepping on one another.
"""

from __future__ import annotations

import pytest

from finops_api.auth import JWT_SIGNING_SECRET_ENV

#: A deterministic test-only HS256 signing secret. Never used outside tests.
TEST_JWT_SECRET = "test-signing-secret-do-not-use-in-prod"


@pytest.fixture(autouse=True)
def _jwt_signing_secret(monkeypatch: pytest.MonkeyPatch) -> str:
    """Ensure ``JWT_SIGNING_SECRET`` is configured for every test.

    Applied automatically so any test that exercises the Auth_Guard has a valid
    signing secret available. ``monkeypatch`` restores the prior environment
    after each test, keeping the fixture idempotent and side-effect free.
    """
    monkeypatch.setenv(JWT_SIGNING_SECRET_ENV, TEST_JWT_SECRET)
    return TEST_JWT_SECRET
