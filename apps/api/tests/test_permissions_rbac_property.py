"""Property test — deny-by-default RBAC scope enforcement.

# Feature: api-graphql-and-realtime, Property 1: RBAC is deny-by-default and permits iff scopes are satisfied

For any required-scope set ``R`` and any ``TenantContext.scopes`` set ``S``,
``ScopeRequired(*R).has_permission`` returns ``True`` iff ``R ⊆ S``. Otherwise it
raises an Authorization_Error (a :class:`graphql.GraphQLError` whose extensions
``code`` is ``"FORBIDDEN"``), the resolver body is never invoked, and no domain
data is returned.

**Validates: Requirements 1.2, 1.3, 1.4, 1.5**
"""

from __future__ import annotations

import types

import pytest
from graphql import GraphQLError
from hypothesis import given, settings
from hypothesis import strategies as st

from finops_api.auth import TenantContext
from finops_api.graphql.permissions import ScopeRequired

# A small, fixed pool of scope strings to draw required (R) and granted (S)
# subsets from. Keeping the pool small guarantees Hypothesis frequently produces
# both the R ⊆ S (permit) and R ⊄ S (deny) cases within the same run.
_SCOPE_POOL = [
    "ledger:read",
    "ledger:write",
    "invoice:approve",
    "x:y",
    "a:b",
    "admin:all",
]

_scope_sets = st.lists(st.sampled_from(_SCOPE_POOL), max_size=len(_SCOPE_POOL))


def _make_info(scopes: list[str]) -> types.SimpleNamespace:
    """Build a fake Strawberry ``info`` carrying a TenantContext with ``scopes``.

    ``_tenant_context_from_info`` accepts a dict context with key
    ``"tenant_context"``, so a SimpleNamespace whose ``.context`` is that dict is
    the simplest faithful stand-in for the real resolver info.
    """
    ctx = TenantContext(
        user_id="user-1",
        tenant_id="tenant-1",
        schema_name="schema_1",
        scopes=list(scopes),
    )
    return types.SimpleNamespace(context={"tenant_context": ctx})


@given(required=_scope_sets, granted=_scope_sets)
@settings(max_examples=300)
def test_rbac_permits_iff_required_subset_of_granted(
    required: list[str], granted: list[str]
) -> None:
    """has_permission returns True iff R ⊆ S, else raises FORBIDDEN with no data.

    **Validates: Requirements 1.2, 1.3, 1.4, 1.5**
    """
    guard = ScopeRequired(*required)
    info = _make_info(granted)
    expected_permit = set(required) <= set(granted)

    if expected_permit:
        # Every required scope is granted: the guard permits the resolver to run
        # (Requirement 1.4) and returns True without raising.
        assert guard.has_permission(None, info) is True
    else:
        # At least one required scope is missing: deny-by-default. The guard
        # raises an Authorization_Error (FORBIDDEN), never returning True — so
        # the resolver body is never invoked and no domain data is returned
        # (Requirements 1.2, 1.3, 1.5).
        with pytest.raises(GraphQLError) as exc_info:
            guard.has_permission(None, info)
        assert exc_info.value.extensions == {"code": "FORBIDDEN"}
