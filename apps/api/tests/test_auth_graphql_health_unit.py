"""Unit tests for the Auth_Guard, the GraphQL tenant-context perimeter, and the
unauthenticated ``GET /health`` route.

These example-based tests complement the property suites by pinning down the
concrete 401 / 403 / success paths the perimeter must honor:

* :func:`finops_api.auth.get_tenant_context` and its pure core
  ``_resolve_tenant_context`` — success, first-match selection, and the 401/403
  rejection paths (Requirements 5.1, 5.6 indirectly via /health below).
* The GraphQL ``TenantContextRequired`` guard — ``UNAUTHENTICATED`` when no
  context is resolved, ``FORBIDDEN`` on a ``tenantId`` mismatch, and a clean
  success when the context matches (Requirements 6.2, 6.3, 6.4).
* The unauthenticated ``GET /health`` liveness route (Requirement 5.6).

The autouse ``_jwt_signing_secret`` fixture in ``conftest.py`` supplies the
HS256 signing secret, so tokens here are signed with :data:`TEST_JWT_SECRET`.
"""

from __future__ import annotations

import time

import jwt
import pytest
from fastapi import HTTPException, status
from fastapi.security import HTTPAuthorizationCredentials
from fastapi.testclient import TestClient

from finops_api.auth import (
    JWT_ALGORITHM,
    TenantContext,
    _resolve_tenant_context,
    get_tenant_context,
)
from finops_api.graphql_schema import schema
from finops_api.main import app

from conftest import TEST_JWT_SECRET

# A timestamp comfortably in the future so a decoded token is not rejected for
# expiry; isolating the claim/mapping logic from the expiry check.
_FAR_FUTURE_EXP = int(time.time()) + 3600


def _make_token(
    *,
    sub: str = "user-123",
    active: str = "tenant-a",
    mappings: list[dict] | None = None,
    exp: int = _FAR_FUTURE_EXP,
    secret: str = TEST_JWT_SECRET,
) -> str:
    """Encode an HS256 JWT for the Auth_Guard under test.

    Defaults produce a fully valid token whose ``active_tenant_context`` is
    present among the mappings, i.e. one that resolves to a TenantContext.
    """
    if mappings is None:
        mappings = [
            {"tenant_id": active, "schema_name": "schema_a", "scopes": ["read"]}
        ]
    payload = {
        "sub": sub,
        "active_tenant_context": active,
        "tenant_mappings": mappings,
        "exp": exp,
    }
    return jwt.encode(payload, secret, algorithm=JWT_ALGORITHM)


def _bearer(token: str) -> HTTPAuthorizationCredentials:
    """Wrap a raw token as parsed ``Authorization: Bearer`` credentials."""
    return HTTPAuthorizationCredentials(scheme="Bearer", credentials=token)


# --------------------------------------------------------------------------- #
# Auth_Guard — success path (Requirement 5.1) and first-match (5.4 supporting)
# --------------------------------------------------------------------------- #
def test_resolve_tenant_context_success_maps_all_fields() -> None:
    """A valid token whose active context is mapped yields a full TenantContext.

    Validates: Requirements 5.1
    """
    token = _make_token(
        sub="user-123",
        active="tenant-a",
        mappings=[
            {"tenant_id": "tenant-a", "schema_name": "schema_a", "scopes": ["read", "write"]}
        ],
    )

    ctx = _resolve_tenant_context(token)

    assert ctx == TenantContext(
        user_id="user-123",
        tenant_id="tenant-a",
        schema_name="schema_a",
        scopes=["read", "write"],
    )


def test_resolve_tenant_context_selects_first_matching_mapping() -> None:
    """When several mappings share the active tenant id, the first one wins.

    Validates: Requirements 5.1
    """
    token = _make_token(
        active="tenant-a",
        mappings=[
            {"tenant_id": "tenant-other", "schema_name": "schema_other", "scopes": []},
            {"tenant_id": "tenant-a", "schema_name": "schema_first", "scopes": ["a"]},
            {"tenant_id": "tenant-a", "schema_name": "schema_second", "scopes": ["b"]},
        ],
    )

    ctx = _resolve_tenant_context(token)

    assert ctx.schema_name == "schema_first"
    assert ctx.scopes == ["a"]


async def test_get_tenant_context_success_returns_context() -> None:
    """The async dependency returns the resolved context for a valid token.

    Validates: Requirements 5.1
    """
    token = _make_token(sub="user-9", active="tenant-z",
                        mappings=[{"tenant_id": "tenant-z", "schema_name": "s_z", "scopes": []}])

    ctx = await get_tenant_context(credentials=_bearer(token))

    assert ctx.user_id == "user-9"
    assert ctx.tenant_id == "tenant-z"
    assert ctx.schema_name == "s_z"


# --------------------------------------------------------------------------- #
# Auth_Guard — 401 paths (Requirements 5.2, 5.7)
# --------------------------------------------------------------------------- #
async def test_get_tenant_context_missing_bearer_raises_401() -> None:
    """A missing Authorization header (credentials None) is a 401.

    Validates: Requirements 5.7
    """
    with pytest.raises(HTTPException) as exc_info:
        await get_tenant_context(credentials=None)

    assert exc_info.value.status_code == status.HTTP_401_UNAUTHORIZED


async def test_get_tenant_context_empty_bearer_raises_401() -> None:
    """An empty bearer token is treated as missing credentials (401).

    Validates: Requirements 5.7
    """
    with pytest.raises(HTTPException) as exc_info:
        await get_tenant_context(credentials=_bearer(""))

    assert exc_info.value.status_code == status.HTTP_401_UNAUTHORIZED


def test_resolve_tenant_context_invalid_signature_raises_401() -> None:
    """A token signed with the wrong secret is rejected with 401.

    Validates: Requirements 5.2
    """
    token = _make_token(secret=TEST_JWT_SECRET + "-wrong")

    with pytest.raises(HTTPException) as exc_info:
        _resolve_tenant_context(token)

    assert exc_info.value.status_code == status.HTTP_401_UNAUTHORIZED


def test_resolve_tenant_context_expired_token_raises_401() -> None:
    """A token whose ``exp`` is in the past is rejected with 401.

    Validates: Requirements 5.2
    """
    token = _make_token(exp=int(time.time()) - 60)

    with pytest.raises(HTTPException) as exc_info:
        _resolve_tenant_context(token)

    assert exc_info.value.status_code == status.HTTP_401_UNAUTHORIZED


# --------------------------------------------------------------------------- #
# Auth_Guard — 403 BOLA path (Requirement 5.3)
# --------------------------------------------------------------------------- #
def test_resolve_tenant_context_active_not_in_mappings_raises_403() -> None:
    """An active tenant absent from the mappings is a 403, not a context.

    Validates: Requirements 5.1
    """
    token = _make_token(
        active="tenant-unmapped",
        mappings=[
            {"tenant_id": "tenant-a", "schema_name": "schema_a", "scopes": []},
            {"tenant_id": "tenant-b", "schema_name": "schema_b", "scopes": []},
        ],
    )

    with pytest.raises(HTTPException) as exc_info:
        _resolve_tenant_context(token)

    assert exc_info.value.status_code == status.HTTP_403_FORBIDDEN


# --------------------------------------------------------------------------- #
# GraphQL perimeter guard (Requirements 6.2, 6.3, 6.4)
# --------------------------------------------------------------------------- #
_BALANCES_QUERY = "query($t: ID!) { getAccountBalances(tenantId: $t) { accountId balance } }"


def _context(tenant_context: TenantContext | None) -> dict[str, object]:
    """Build a GraphQL execution context mirroring ``main.get_graphql_context``."""
    return {"tenant_context": tenant_context, "request": None}


def test_graphql_missing_context_returns_unauthenticated_and_no_data() -> None:
    """Without a resolved context the guard emits UNAUTHENTICATED and no data.

    The resolver must not run, so ``data`` is null while an error is present.

    Validates: Requirements 6.2, 6.3
    """
    result = schema.execute_sync(
        _BALANCES_QUERY,
        variable_values={"t": "tenant-a"},
        context_value=_context(None),
    )

    assert result.errors, "guard must produce a GraphQL error"
    assert result.errors[0].extensions.get("code") == "UNAUTHENTICATED"
    # Resolver was never invoked: no tenant data is returned.
    assert result.data is None


def test_graphql_tenant_id_mismatch_returns_forbidden_and_no_data() -> None:
    """A ``tenantId`` differing from the context yields FORBIDDEN and no data.

    Validates: Requirements 6.4
    """
    ctx = TenantContext(
        user_id="user-1", tenant_id="tenant-a", schema_name="schema_a", scopes=[]
    )

    result = schema.execute_sync(
        _BALANCES_QUERY,
        variable_values={"t": "tenant-DIFFERENT"},
        context_value=_context(ctx),
    )

    assert result.errors, "guard must produce a GraphQL error"
    assert result.errors[0].extensions.get("code") == "FORBIDDEN"
    assert result.data is None


def test_graphql_matching_context_resolves_successfully() -> None:
    """A matching context+``tenantId`` passes the guard and returns data.

    Validates: Requirements 6.2
    """
    ctx = TenantContext(
        user_id="user-1", tenant_id="tenant-a", schema_name="schema_a", scopes=[]
    )

    result = schema.execute_sync(
        _BALANCES_QUERY,
        variable_values={"t": "tenant-a"},
        context_value=_context(ctx),
    )

    assert result.errors is None, result.errors
    assert result.data is not None
    balances = result.data["getAccountBalances"]
    assert isinstance(balances, list) and len(balances) >= 1
    # Monetary fields surface as strings (verbatim passthrough contract).
    assert isinstance(balances[0]["balance"], str)


# --------------------------------------------------------------------------- #
# Unauthenticated health route (Requirement 5.6)
# --------------------------------------------------------------------------- #
def test_health_route_is_unauthenticated_and_returns_ok() -> None:
    """``GET /health`` returns 200 ``{"status": "ok"}`` without any bearer token.

    Validates: Requirements 5.6
    """
    client = TestClient(app)

    response = client.get("/health")

    assert response.status_code == status.HTTP_200_OK
    assert response.json() == {"status": "ok"}
