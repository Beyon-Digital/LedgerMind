"""Fast property test for negative-pagination rejection.

# Feature: api-graphql-and-realtime, Property 7: Negative pagination arguments are rejected

This is a fast, in-process property test (Hypothesis, >=100 iterations; no DB,
no network) covering the design's **Property 7**. For any ``limit < 0`` or
``offset < 0``,
:func:`finops_api.graphql.resolvers_read.resolve_transaction_ledger` raises a
``BAD_USER_INPUT`` validation error (a :class:`graphql.GraphQLError`) *before*
performing any read of ``projected_ledger_entries``.

**Test approach (fast, no DB).** The read path is *spied*: the
``resolve_connection`` name bound into
:mod:`finops_api.graphql.resolvers_read` is patched with a stand-in that raises
``AssertionError`` the instant it is invoked. Because a negative ``limit`` or
``offset`` must be rejected *before any connection is opened*, the spy must
never be called — any read attempt collapses the property. The ``registry`` and
``catalog`` arguments are inert placeholders (``object()``) since validation
short-circuits before they are ever used.

``resolve_transaction_ledger`` is a coroutine, so each example drives it through
:func:`asyncio.run` from inside a plain synchronous Hypothesis test (avoiding
the known friction between ``pytest-asyncio`` auto mode and ``@given`` on async
test functions).

**Validates: Requirements 3.7**
"""

from __future__ import annotations

import asyncio
from unittest.mock import patch

import pytest
from graphql import GraphQLError
from hypothesis import given, settings
from hypothesis import strategies as st

from finops_api.auth import TenantContext

# >=100 iterations as required by the property; deadline disabled because
# Hypothesis shrinking can occasionally exceed the default per-example deadline
# even though each example is cheap (no DB — the read path is spied out).
_PBT_SETTINGS = settings(max_examples=200, deadline=None)


class _ExplodingConnectionSpy:
    """A ``resolve_connection`` stand-in that must never be invoked.

    Property 7 demands that a negative ``limit``/``offset`` be rejected *before*
    any read of ``projected_ledger_entries``. If validation is correctly placed
    ahead of the read, this spy is never called; any invocation raises
    immediately, failing the property loud and clear.
    """

    def __init__(self) -> None:
        self.called = False

    def __call__(self, *args: object, **kwargs: object) -> object:
        self.called = True
        raise AssertionError(
            "resolve_connection was invoked for negative pagination args — "
            "a read was attempted before/despite validation"
        )


@st.composite
def negative_pagination(draw: st.DrawFn) -> tuple[int, int]:
    """Draw ``(limit, offset)`` where at least one value is negative.

    Each of ``limit`` and ``offset`` is drawn from the full integer domain, then
    we ``assume`` the invalid condition (``limit < 0 or offset < 0``) so every
    retained example exercises the rejection path. The cases cover: only
    ``limit`` negative, only ``offset`` negative, and both negative — including
    extreme magnitudes.
    """
    limit = draw(st.integers())
    offset = draw(st.integers())
    # Bias toward retained examples: if neither is negative, flip one negative.
    if limit >= 0 and offset >= 0:
        if draw(st.booleans()):
            limit = -1 - limit
        else:
            offset = -1 - offset
    return limit, offset


def tenant_contexts() -> st.SearchStrategy[TenantContext]:
    """Draw an arbitrary authorized ``TenantContext`` (identity is irrelevant)."""
    return st.builds(
        TenantContext,
        user_id=st.text(min_size=1, max_size=24),
        tenant_id=st.text(min_size=1, max_size=24),
        schema_name=st.text(min_size=1, max_size=24),
        scopes=st.just(["ledger:read"]),
    )


# --------------------------------------------------------------------------- #
# Property 7 — negative limit/offset is rejected with BAD_USER_INPUT before any
#              read of projected_ledger_entries is attempted.
# --------------------------------------------------------------------------- #
@_PBT_SETTINGS
@given(ctx=tenant_contexts(), pagination=negative_pagination())
def test_negative_pagination_rejected_before_any_read(
    ctx: TenantContext,
    pagination: tuple[int, int],
) -> None:
    """∀ limit<0 or offset<0: raise BAD_USER_INPUT and perform no read.

    **Validates: Requirements 3.7**
    """
    limit, offset = pagination
    assert limit < 0 or offset < 0  # invariant of the generator

    import finops_api.graphql.resolvers_read as resolvers_read

    spy = _ExplodingConnectionSpy()

    # Inert placeholders: validation short-circuits before these are touched.
    registry = object()
    catalog = object()

    # Patch the name bound in the resolver module via a context manager so the
    # spy is freshly installed and torn down for every Hypothesis example
    # (avoiding the function-scoped-fixture pitfall with ``@given``).
    with patch.object(resolvers_read, "resolve_connection", spy):
        with pytest.raises(GraphQLError) as exc_info:
            asyncio.run(
                resolvers_read.resolve_transaction_ledger(
                    registry, catalog, ctx, limit, offset
                )
            )

    # The rejection is a BAD_USER_INPUT validation error.
    assert exc_info.value.extensions == {"code": "BAD_USER_INPUT"}

    # No read of projected_ledger_entries was attempted: the spy stayed cold.
    assert spy.called is False
