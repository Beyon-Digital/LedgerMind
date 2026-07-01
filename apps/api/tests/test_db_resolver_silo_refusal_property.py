"""Property-based test for misconfigured-silo connection refusal.

# Feature: data-persistence-foundation, Property 14: Misconfigured silo refuses to fall back

**Property:** For *any* ``ENTERPRISE_SILO`` tenant whose stored
``db_connection_string`` is null or empty, ``resolve_connection`` raises a
``SiloRoutingError`` that *identifies the offending tenant*, and it **never**
opens or yields a connection from the shared ``tenant_pool_engine`` (no silent
fallback to the pool).

    ∀ tenant_id ∈ UUIDs, ∀ dsn ∈ {None, ""},
        a catalog row (tier="ENTERPRISE_SILO", db_connection_string=dsn) ⇒
            entering resolve_connection(...)
                raises SiloRoutingError with .tenant_id == ctx.tenant_id
              ∧ tenant_pool_engine.connect was never called
              ∧ silo_engine(...) was never called
              ∧ no connection was yielded.

This is a **fast, in-process** test (Requirements 7.3, 8.2): the
``Global_Catalog`` is a hand-built fake ``AsyncEngine`` returning a single
synthetic ``ENTERPRISE_SILO`` row, and the engine registry's pool/silo engines
are connect-recording spies that fail loudly if ever touched. No real database
is contacted.

**Validates: Requirements 7.3, 8.2**
"""

from __future__ import annotations

import asyncio
from types import SimpleNamespace

import pytest
from hypothesis import given, settings
from hypothesis import strategies as st

from finops_api.auth import TenantContext
from finops_api.db.connection_resolver import resolve_connection
from finops_api.db.errors import SiloRoutingError

_ENTERPRISE_SILO = "ENTERPRISE_SILO"


# --- Fakes ---------------------------------------------------------------------


class _FakeResult:
    """Stand-in for a SQLAlchemy ``Result`` exposing ``one_or_none``."""

    def __init__(self, row: object) -> None:
        self._row = row

    def one_or_none(self) -> object:
        return self._row


class _FakeCatalogConnection:
    """Async-context-manager connection that returns one synthetic catalog row.

    Mirrors the slice of the ``AsyncConnection`` API the resolver uses:
    ``async with catalog.connect() as conn: await conn.execute(query)``.
    """

    def __init__(self, row: object) -> None:
        self._row = row

    async def __aenter__(self) -> "_FakeCatalogConnection":
        return self

    async def __aexit__(self, *exc: object) -> bool:
        return False

    async def execute(self, _query: object) -> _FakeResult:
        return _FakeResult(self._row)


class _FakeCatalogEngine:
    """Fake ``Global_Catalog`` engine whose row carries the silo tenant state."""

    def __init__(self, row: object) -> None:
        self._row = row

    def connect(self) -> _FakeCatalogConnection:
        return _FakeCatalogConnection(self._row)


class _ConnectSpyEngine:
    """An engine whose ``connect`` is forbidden — it records and then fails.

    Used for the shared pool (and the silo factory's product) so that *any*
    attempt to open a connection during a refused silo resolution is an
    unmistakable, recorded failure rather than a silent fallback.
    """

    def __init__(self, label: str) -> None:
        self._label = label
        self.connect_calls = 0

    def connect(self):  # noqa: ANN201
        self.connect_calls += 1
        raise AssertionError(
            f"{self._label}.connect() was called during a refused silo "
            "resolution — Property 14 (no pool fallback) violated"
        )


class _SpyRegistry:
    """Engine registry whose pool/silo engines must never be reached.

    ``tenant_pool_engine`` is a connect-forbidden spy and ``silo_engine`` records
    every DSN it is asked for; for a null/empty-DSN silo tenant the resolver must
    raise before consulting either.
    """

    def __init__(self) -> None:
        self.tenant_pool_engine = _ConnectSpyEngine("tenant_pool_engine")
        self.silo_engine_calls: list[object] = []
        self._silo_engine = _ConnectSpyEngine("silo_engine")

    def silo_engine(self, dsn: object) -> _ConnectSpyEngine:
        self.silo_engine_calls.append(dsn)
        return self._silo_engine


# --- Generators ----------------------------------------------------------------

# Tenant identifiers are catalog UUIDs surfaced on the context as strings.
_tenant_id = st.uuids().map(str)

# The two "misconfigured silo" DSN variants the property covers: null and empty.
_empty_dsn = st.sampled_from([None, ""])

# Adversarial-but-irrelevant context fields: the property must hold regardless of
# what else the context carries, since routing derives only from the stored row.
_free_text = st.text(max_size=32)
_scopes = st.lists(st.text(max_size=16), max_size=5)


async def _attempt_resolution(registry: _SpyRegistry, catalog: _FakeCatalogEngine, ctx: TenantContext) -> None:
    """Enter the resolver's context manager; the body must never run."""
    async with resolve_connection(registry, catalog, ctx):  # type: ignore[arg-type]
        raise AssertionError(
            "resolve_connection yielded a connection for a misconfigured "
            "ENTERPRISE_SILO tenant — it must refuse (Property 14)"
        )


@settings(max_examples=200)
@given(
    tenant_id=_tenant_id,
    dsn=_empty_dsn,
    user_id=_free_text,
    schema_name=_free_text,
    scopes=_scopes,
    target_schema_name=_free_text,
)
def test_misconfigured_silo_refuses_to_fall_back(
    tenant_id: str,
    dsn: object,
    user_id: str,
    schema_name: str,
    scopes: list[str],
    target_schema_name: str,
) -> None:
    """A null/empty-DSN silo tenant raises SiloRoutingError and opens no pool conn."""
    row = SimpleNamespace(
        tier=_ENTERPRISE_SILO,
        db_connection_string=dsn,
        target_schema_name=target_schema_name,
    )
    catalog = _FakeCatalogEngine(row)
    registry = _SpyRegistry()
    ctx = TenantContext(
        user_id=user_id,
        tenant_id=tenant_id,
        schema_name=schema_name,
        scopes=scopes,
    )

    with pytest.raises(SiloRoutingError) as exc_info:
        asyncio.run(_attempt_resolution(registry, catalog, ctx))

    # The error identifies the offending tenant — by attribute and in its message.
    assert exc_info.value.tenant_id == tenant_id
    assert tenant_id in str(exc_info.value)

    # No fallback: neither the shared pool nor a silo engine was ever consulted.
    assert registry.tenant_pool_engine.connect_calls == 0
    assert registry.silo_engine_calls == []
