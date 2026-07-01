"""Property-based test for the BOLA boundary of the Auth_Guard.

**Property 1: JWT boundary (BOLA)** — for arbitrary ``tenant_mappings`` /
``active_tenant_context`` pairs, if the active context is not among the
mappings, ``get_tenant_context`` (and its pure core ``_resolve_tenant_context``)
raises HTTP 403 and never returns a context.

**Validates: Requirements 5.3, 5.4**
"""

from __future__ import annotations

import asyncio
import os
import time

import jwt
import pytest
from fastapi import HTTPException, status
from fastapi.security import HTTPAuthorizationCredentials
from hypothesis import given
from hypothesis import strategies as st

from finops_api.auth import (
    JWT_ALGORITHM,
    JWT_SIGNING_SECRET_ENV,
    _resolve_tenant_context,
    get_tenant_context,
)

# Tenant identifiers drawn from a constrained alphabet keep generation fast
# while still covering a meaningful slice of the identifier input space.
_tenant_id = st.text(alphabet="abcdefghijklmnopqrstuvwxyz0123456789-", min_size=1, max_size=12)


@st.composite
def _mappings_and_outside_active(draw: st.DrawFn) -> tuple[list[dict], str]:
    """Generate tenant mappings plus an active context NOT among them.

    Returns a ``(tenant_mappings, active_tenant_context)`` pair where the active
    context is guaranteed to differ from every mapping's ``tenant_id`` — the
    precondition of the BOLA property.
    """
    tenant_ids = draw(st.lists(_tenant_id, max_size=5, unique=True))
    # An active context that collides with no mapping. Filtering against the
    # generated set guarantees the BOLA precondition holds.
    active = draw(_tenant_id.filter(lambda candidate: candidate not in tenant_ids))
    mappings = [
        {
            "tenant_id": tid,
            "schema_name": f"schema_{tid}",
            "scopes": draw(st.lists(st.sampled_from(["read", "write", "admin"]), max_size=3)),
        }
        for tid in tenant_ids
    ]
    return mappings, active


def _make_valid_token(mappings: list[dict], active: str) -> str:
    """Build a validly-signed, non-expired HS256 JWT with the given claims."""
    payload = {
        "sub": "user-under-test",
        "active_tenant_context": active,
        "tenant_mappings": mappings,
        "exp": int(time.time()) + 3600,
    }
    # Sign with the secret configured by the autouse conftest fixture.
    return jwt.encode(payload, os.environ[JWT_SIGNING_SECRET_ENV], algorithm=JWT_ALGORITHM)


@given(_mappings_and_outside_active())
def test_resolve_raises_403_when_active_context_not_in_mappings(
    case: tuple[list[dict], str],
) -> None:
    """The pure core raises 403 and returns no context for an out-of-set active."""
    mappings, active = case
    token = _make_valid_token(mappings, active)

    with pytest.raises(HTTPException) as exc_info:
        _resolve_tenant_context(token)

    assert exc_info.value.status_code == status.HTTP_403_FORBIDDEN


@given(_mappings_and_outside_active())
def test_get_tenant_context_raises_403_when_active_context_not_in_mappings(
    case: tuple[list[dict], str],
) -> None:
    """The FastAPI dependency raises 403 and returns no context (BOLA boundary)."""
    mappings, active = case
    token = _make_valid_token(mappings, active)
    credentials = HTTPAuthorizationCredentials(scheme="Bearer", credentials=token)

    with pytest.raises(HTTPException) as exc_info:
        asyncio.run(get_tenant_context(credentials))

    assert exc_info.value.status_code == status.HTTP_403_FORBIDDEN
