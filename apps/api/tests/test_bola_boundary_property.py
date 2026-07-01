"""Property test for the BOLA tenant boundary of the GraphQL perimeter.

# Feature: api-graphql-and-realtime, Property 2: BOLA boundary holds for every operation

For any ``tenantId`` argument ``t`` and any ``TenantContext.tenant_id`` ``c``,
the :class:`~finops_api.graphql_schema.TenantContextRequired` guard — which runs
*before* every guarded resolver — permits the operation (returns ``True``) iff
``str(t) == str(c)``, and when ``str(t) != str(c)`` it raises an
``Authorization_Error`` (``GraphQLError`` with code ``FORBIDDEN``) so the
resolver body is never invoked.

**Validates: Requirements 1.6**
"""

from __future__ import annotations

import types
import uuid

import pytest
from graphql import GraphQLError
from hypothesis import given
from hypothesis import strategies as st

from finops_api.auth import TenantContext
from finops_api.graphql_schema import TenantContextRequired

# The shared, request-state-free guard instance — mirrors how Strawberry holds a
# single permission instance and invokes ``has_permission`` per request.
_GUARD = TenantContextRequired()

# A small pool of tenant-id strings (UUID strings plus short tokens) so that the
# Hypothesis pairings produce both equal (t == c) and unequal (t != c) cases
# frequently within the generated examples.
_TENANT_POOL = [
    str(uuid.UUID(int=0)),
    str(uuid.UUID(int=1)),
    "11111111-1111-1111-1111-111111111111",
    "22222222-2222-2222-2222-222222222222",
    "tenant-a",
    "tenant-b",
]

_tenant_id = st.one_of(
    st.sampled_from(_TENANT_POOL),
    st.uuids().map(str),
    st.text(alphabet="abcdefghijklmnopqrstuvwxyz0123456789-", min_size=1, max_size=12),
)


def _info_with_context(tenant_id: str) -> types.SimpleNamespace:
    """Build a fake Strawberry ``info`` whose context carries a TenantContext."""
    ctx = TenantContext(
        user_id="user-under-test",
        tenant_id=tenant_id,
        schema_name=f"schema_{tenant_id}",
        scopes=[],
    )
    return types.SimpleNamespace(context={"tenant_context": ctx})


@given(t=_tenant_id, c=_tenant_id)
def test_bola_boundary_permits_iff_tenant_ids_match(t: str, c: str) -> None:
    """∀ (t, c): guard returns True iff str(t)==str(c), else raises FORBIDDEN.

    When ``t != c`` the guard must raise an ``Authorization_Error`` (a
    ``GraphQLError`` carrying the ``FORBIDDEN`` code) and never return ``True``,
    so the guarded resolver body is never reached.

    **Validates: Requirements 1.6**
    """
    info = _info_with_context(c)

    if str(t) == str(c):
        assert _GUARD.has_permission(None, info, tenant_id=t) is True
    else:
        with pytest.raises(GraphQLError) as exc_info:
            _GUARD.has_permission(None, info, tenant_id=t)
        assert exc_info.value.extensions == {"code": "FORBIDDEN"}


@given(c=_tenant_id)
def test_bola_boundary_permits_when_argument_matches_context(c: str) -> None:
    """The matching case (t == c) always permits the operation.

    **Validates: Requirements 1.6**
    """
    info = _info_with_context(c)
    assert _GUARD.has_permission(None, info, tenant_id=c) is True
