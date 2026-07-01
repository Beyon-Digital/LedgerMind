"""Property-based test for unknown-tenant connection resolution.

# Feature: data-persistence-foundation, Property 13: Unknown tenant yields a resolution error

**Property:** For *any* ``tenant_id`` that has no corresponding row in the
``Global_Catalog`` ``tenants`` table, entering ``resolve_connection`` raises a
``TenantResolutionError`` and yields **no** connection.

    ∀ tenant_id t with no catalog row,
        resolve_connection(registry, catalog, ctx(t))
            raises TenantResolutionError
          ∧ no AsyncConnection is ever yielded.

This is a fast, in-process test — no database is contacted. The catalog is an
in-memory fake whose ``connect().execute(...).one_or_none()`` always returns
``None`` (i.e. *no tenant row matches any id*), so every generated ``tenant_id``
resolves to "unknown". Generated ids span valid UUID objects, UUID strings, and
arbitrary free-text strings; all must fail resolution identically.

**Validates: Requirements 8.4**
"""

from __future__ import annotations

import uuid
from typing import Any

import pytest
from hypothesis import given, settings
from hypothesis import strategies as st

from finops_api.auth import TenantContext
from finops_api.db.connection_resolver import resolve_connection
from finops_api.db.errors import TenantResolutionError


# --- In-memory catalog fake (no database) -------------------------------------


class _EmptyResult:
    """A query result that matches no tenant row.

    Mirrors the slice of the SQLAlchemy ``Result`` surface the resolver uses:
    ``one_or_none()`` returning ``None`` is exactly the "no catalog row" signal
    that drives the unknown-tenant path (Requirement 8.4).
    """

    def one_or_none(self) -> None:
        return None


class _FakeCatalogConnection:
    """A fake catalog connection whose every lookup finds no tenant."""

    def __init__(self, owner: "_FakeCatalogEngine") -> None:
        self._owner = owner

    async def execute(self, *_args: Any, **_kwargs: Any) -> _EmptyResult:
        self._owner.execute_calls += 1
        return _EmptyResult()


class _FakeCatalogConnectContext:
    """Async context manager mimicking ``AsyncEngine.connect()``."""

    def __init__(self, owner: "_FakeCatalogEngine") -> None:
        self._owner = owner

    async def __aenter__(self) -> _FakeCatalogConnection:
        return _FakeCatalogConnection(self._owner)

    async def __aexit__(self, *_exc: Any) -> bool:
        return False


class _FakeCatalogEngine:
    """A stand-in ``Global_Catalog`` engine holding no tenant rows.

    Only the ``connect()`` entry point the resolver touches is implemented; any
    ``execute`` against it yields ``one_or_none() -> None``.
    """

    def __init__(self) -> None:
        self.execute_calls = 0

    def connect(self) -> _FakeCatalogConnectContext:
        return _FakeCatalogConnectContext(self)


class _ExplodingEngine:
    """An engine that fails loudly if anyone tries to open a connection.

    Routing must never reach a real engine for an unknown tenant, so both the
    pool engine and any silo engine are wired to detonate on use, proving "no
    connection" structurally rather than only by the absence of a yield.
    """

    def __init__(self, label: str) -> None:
        self._label = label

    def connect(self) -> Any:  # pragma: no cover - must never be called
        raise AssertionError(
            f"{self._label} engine was used while resolving an unknown tenant"
        )


class _FakeRegistry:
    """A minimal ``EngineRegistry`` stand-in for the unknown-tenant path.

    The resolver only consults the registry *after* a tenant row is found, which
    never happens here; the engines therefore explode if ever touched.
    """

    def __init__(self) -> None:
        self.tenant_pool_engine = _ExplodingEngine("tenant_pool")

    def silo_engine(self, _dsn: str) -> Any:  # pragma: no cover - never called
        raise AssertionError("silo_engine was used while resolving an unknown tenant")


# --- Generators ---------------------------------------------------------------

#: Arbitrary tenant ids: real UUID objects, UUID strings, and free-text strings.
#: Every one of them is absent from the (empty) fake catalog.
_tenant_ids = st.one_of(
    st.uuids(),
    st.uuids().map(str),
    st.text(max_size=48),
)


def _make_context(tenant_id: object) -> TenantContext:
    """Build a ``TenantContext`` carrying an arbitrary, unknown ``tenant_id``."""
    return TenantContext(
        user_id=str(uuid.uuid4()),
        tenant_id=tenant_id,  # type: ignore[arg-type]
        schema_name="tenant_irrelevant",
        scopes=[],
    )


# --- Property -----------------------------------------------------------------


@settings(max_examples=200)
@given(tenant_id=_tenant_ids)
async def test_unknown_tenant_raises_and_yields_no_connection(tenant_id: object) -> None:
    """Any tenant_id absent from the catalog raises and never yields a connection."""
    registry = _FakeRegistry()
    catalog = _FakeCatalogEngine()
    ctx = _make_context(tenant_id)

    yielded = False
    with pytest.raises(TenantResolutionError) as exc_info:
        async with resolve_connection(registry, catalog, ctx):  # type: ignore[arg-type]
            # Reaching the body would mean a connection was yielded for an
            # unknown tenant — the property forbids it.
            yielded = True

    # No connection may have been yielded.
    assert yielded is False

    # The error identifies the offending tenant id (carried verbatim).
    assert exc_info.value.tenant_id == tenant_id
