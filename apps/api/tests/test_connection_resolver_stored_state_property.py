"""Property-based test for routing that depends only on stored tenant state.

# Feature: data-persistence-foundation, Property 12: Routing depends only on stored tenant state

**Property:** for any tenant and any adversarial extra/altered ``TenantContext``
fields beyond ``tenant_id``, the resolved routing target equals the one computed
*solely* from the stored ``tier``/routing fields of that tenant's catalog row.

    ∀ tenant_id, ∀ ctx_a, ctx_b with ctx_a.tenant_id == ctx_b.tenant_id == tenant_id
        but arbitrary (adversarial) ctx.user_id / ctx.schema_name / ctx.scopes:
            resolve(ctx_a) == resolve(ctx_b) == target_from_stored_row(tenant_id)

In particular a ``STARTUP_POOL`` tenant must route to the schema taken from the
**stored** ``target_schema_name``, never from ``ctx.schema_name`` — even when the
context carries a different, valid-looking schema name that would route
elsewhere if naively trusted.

This is a FAST, in-process test: the ``Global_Catalog`` is a hand-built fake
``AsyncEngine`` returning a single fixed stored row, and the routing-target
engines are constructed but never connected (we compare the resolved
:class:`ResolvedConnection` — engine identity + schema name — without opening a
real connection). No database is involved.

**Validates: Requirements 8.5**
"""

from __future__ import annotations

import asyncio
import uuid
from dataclasses import dataclass
from typing import Any

import pytest
from hypothesis import given, settings
from hypothesis import strategies as st
from sqlalchemy.ext.asyncio import create_async_engine

from finops_api.auth import TenantContext
from finops_api.db.config import EngineRegistry
from finops_api.db.connection_resolver import ResolvedConnection, _resolve_target
from finops_api.db.identifiers import assert_safe_schema_name

# --- Tier labels (mirrored from the resolver, kept local to the test) ----------

_STARTUP_POOL = "STARTUP_POOL"
_ENTERPRISE_SILO = "ENTERPRISE_SILO"

# --- Fixed stored routing values -----------------------------------------------

#: The SQL-safe schema the STARTUP_POOL tenant is stored as routing to. The
#: adversarial contexts deliberately carry *different* schema names; routing must
#: still resolve to this stored value and no other.
_STORED_POOL_SCHEMA = "tenant_stored_acme"

#: The DSN the ENTERPRISE_SILO tenant is stored as routing to.
_STORED_SILO_DSN = "postgresql+asyncpg://silo_user:silo_pw@silo-host:5432/silo_db"

# --- Engine registry (constructed once; never connected) -----------------------
#
# create_async_engine builds an engine object lazily and opens no connection
# until used, so these are safe to construct at import time. We only compare them
# by identity, never connect through them — that keeps the test fast and DB-free.

_REGISTRY = EngineRegistry(
    global_catalog_engine=create_async_engine(
        "postgresql+asyncpg://u:p@catalog-host:5432/global_catalog"
    ),
    tenant_pool_engine=create_async_engine(
        "postgresql+asyncpg://u:p@pool-host:5432/tenant_pool"
    ),
)


# --- Fake Global_Catalog engine ------------------------------------------------
#
# Models exactly the surface _resolve_target touches:
#   async with catalog.connect() as conn:
#       result = await conn.execute(query)
#       row = result.one_or_none()
# It returns one fixed stored row regardless of the query, keyed conceptually on
# the single tenant under test. Because both adversarial contexts share the same
# tenant_id, the stored row they resolve against is identical — so any difference
# in the resolved target could only come from a non-tenant_id context field,
# which is precisely what the property forbids.


@dataclass(frozen=True)
class _StoredTenantRow:
    """The subset of a ``tenants`` row the resolver reads to route."""

    tier: str
    db_connection_string: str | None
    target_schema_name: str


class _FakeResult:
    def __init__(self, row: _StoredTenantRow) -> None:
        self._row = row

    def one_or_none(self) -> _StoredTenantRow:
        return self._row


class _FakeCatalogConnection:
    def __init__(self, row: _StoredTenantRow) -> None:
        self._row = row

    async def __aenter__(self) -> "_FakeCatalogConnection":
        return self

    async def __aexit__(self, *_exc: object) -> bool:
        return False

    async def execute(self, _query: Any) -> _FakeResult:
        # The stored state is independent of anything but the tenant row itself.
        return _FakeResult(self._row)


class _FakeCatalogEngine:
    """Minimal stand-in for the ``Global_Catalog`` :class:`AsyncEngine`."""

    def __init__(self, row: _StoredTenantRow) -> None:
        self._row = row

    def connect(self) -> _FakeCatalogConnection:
        return _FakeCatalogConnection(self._row)


# --- Generators ----------------------------------------------------------------

# Arbitrary, possibly hostile, free-text values for the non-tenant_id fields.
_free_text = st.text(
    alphabet=st.characters(min_codepoint=32, max_codepoint=126),
    max_size=40,
)

# Valid-looking schema names that, if the resolver naively trusted
# ctx.schema_name, would steer a STARTUP_POOL tenant to the WRONG schema.
_decoy_schema_names = st.from_regex(r"[a-z_][a-z0-9_]{0,30}", fullmatch=True)

# The adversarial schema field mixes plausible decoys with arbitrary junk
# (quotes, semicolons, whitespace, etc.) the context might carry.
_adversarial_schema = st.one_of(_decoy_schema_names, _free_text)

_scopes = st.lists(_free_text, max_size=5)


@st.composite
def _adversarial_other_fields(draw: st.DrawFn) -> dict[str, Any]:
    """Draw adversarial values for every context field except ``tenant_id``."""
    return {
        "user_id": draw(_free_text),
        "schema_name": draw(_adversarial_schema),
        "scopes": draw(_scopes),
    }


@st.composite
def _shared_tenant_scenario(draw: st.DrawFn) -> tuple[str, dict[str, Any], dict[str, Any]]:
    """Draw one tenant_id plus two independent adversarial field sets.

    Both contexts share the tenant_id (the only field allowed to influence
    routing); everything else is adversarially different between them.
    """
    tenant_id = str(draw(st.uuids()))
    return tenant_id, draw(_adversarial_other_fields()), draw(_adversarial_other_fields())


def _expected_target(row: _StoredTenantRow) -> ResolvedConnection:
    """Compute the routing target *solely* from the stored row (the oracle)."""
    if row.tier == _ENTERPRISE_SILO:
        assert row.db_connection_string  # guaranteed by the scenarios below
        return ResolvedConnection(
            engine=_REGISTRY.silo_engine(row.db_connection_string),
            schema_name=None,
        )
    return ResolvedConnection(
        engine=_REGISTRY.tenant_pool_engine,
        schema_name=assert_safe_schema_name(row.target_schema_name),
    )


# Each scenario: the stored row for the tenant under test, parametrized over both
# tiers. The silo row carries a non-empty DSN; the pool row a SQL-safe schema.
_STORED_ROWS = [
    pytest.param(
        _StoredTenantRow(
            tier=_STARTUP_POOL,
            db_connection_string=None,
            target_schema_name=_STORED_POOL_SCHEMA,
        ),
        id="STARTUP_POOL",
    ),
    pytest.param(
        _StoredTenantRow(
            tier=_ENTERPRISE_SILO,
            db_connection_string=_STORED_SILO_DSN,
            # A silo tenant ignores target_schema_name for routing; supply a
            # value to prove it never leaks into the resolved target.
            target_schema_name="ignored_silo_template_schema",
        ),
        id="ENTERPRISE_SILO",
    ),
]


@pytest.mark.parametrize("stored_row", _STORED_ROWS)
@settings(max_examples=150, deadline=None)
@given(scenario=_shared_tenant_scenario())
def test_routing_depends_only_on_stored_tenant_state(
    stored_row: _StoredTenantRow,
    scenario: tuple[str, dict[str, Any], dict[str, Any]],
) -> None:
    """Resolution is invariant to every context field other than ``tenant_id``.

    Two contexts sharing a ``tenant_id`` but differing adversarially in all other
    fields resolve to the identical target, and that target equals the one
    derived solely from the stored row.
    """
    tenant_id, fields_a, fields_b = scenario

    ctx_a = TenantContext(tenant_id=tenant_id, **fields_a)
    ctx_b = TenantContext(tenant_id=tenant_id, **fields_b)

    catalog = _FakeCatalogEngine(stored_row)

    resolved_a = asyncio.run(_resolve_target(_REGISTRY, catalog, ctx_a))
    resolved_b = asyncio.run(_resolve_target(_REGISTRY, catalog, ctx_b))

    expected = _expected_target(stored_row)

    # 1. Routing is invariant across the two adversarial contexts: identical
    #    engine (by identity) and identical schema target.
    assert resolved_a == resolved_b
    assert resolved_a.engine is resolved_b.engine

    # 2. The resolved target equals the one computed solely from the stored row.
    assert resolved_a == expected
    assert resolved_a.engine is expected.engine
    assert resolved_a.schema_name == expected.schema_name

    # 3. Tier-specific reinforcement of "stored, not client-supplied".
    if stored_row.tier == _STARTUP_POOL:
        # Routes to the STORED schema — never to either context's schema_name.
        assert resolved_a.schema_name == _STORED_POOL_SCHEMA
        assert resolved_a.engine is _REGISTRY.tenant_pool_engine
        for ctx in (ctx_a, ctx_b):
            if ctx.schema_name != _STORED_POOL_SCHEMA:
                assert resolved_a.schema_name != ctx.schema_name
    else:
        # Routes to the cached engine for the STORED DSN, with no schema scope.
        assert resolved_a.schema_name is None
        assert resolved_a.engine is _REGISTRY.silo_engine(_STORED_SILO_DSN)


def test_resolved_target_uses_tenant_id_not_context_schema_unit() -> None:
    """Concrete example: a hostile ctx.schema_name cannot redirect routing.

    Anchors the property with a fixed, readable case — a STARTUP_POOL tenant
    whose context claims a different schema still routes to the stored schema.
    """
    tenant_id = str(uuid.uuid4())
    stored_row = _StoredTenantRow(
        tier=_STARTUP_POOL,
        db_connection_string=None,
        target_schema_name=_STORED_POOL_SCHEMA,
    )
    catalog = _FakeCatalogEngine(stored_row)

    honest = TenantContext(
        user_id="u1", tenant_id=tenant_id, schema_name=_STORED_POOL_SCHEMA, scopes=[]
    )
    hostile = TenantContext(
        user_id="attacker",
        tenant_id=tenant_id,
        schema_name="tenant_victim_other",  # would steer elsewhere if trusted
        scopes=["admin"],
    )

    resolved_honest = asyncio.run(_resolve_target(_REGISTRY, catalog, honest))
    resolved_hostile = asyncio.run(_resolve_target(_REGISTRY, catalog, hostile))

    assert resolved_honest == resolved_hostile
    assert resolved_hostile.schema_name == _STORED_POOL_SCHEMA
    assert resolved_hostile.engine is _REGISTRY.tenant_pool_engine
