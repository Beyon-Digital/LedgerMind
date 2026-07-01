"""DB-backed property test for tenant isolation across resolutions.

# Feature: data-persistence-foundation, Property 11: Tenant isolation holds across resolutions

**Property:** for any two distinct tenants ``A`` and ``B`` (distinct
``tenant_id`` values bound to distinct ``STARTUP_POOL`` schemas) and any
resolution order, a connection resolved for one tenant resolves *unqualified*
table names to that tenant's own schema and **never** the other's — regardless
of resolution order or shared engine/pool state.

    ∀ distinct tenants A, B and any order in which they are resolved:
        a write issued through A's resolved connection lands only in A's schema,
        a write issued through B's resolved connection lands only in B's schema,
        and an unqualified read through B's connection never observes A's write
        (and vice versa).

This stands up a **real** PostgreSQL via Testcontainers (one container for the
whole module). During setup it applies ``upgrade_global_catalog`` once and
provisions a small fixed *pool* of distinct ``STARTUP_POOL`` tenant schemas by
applying ``upgrade_tenant_template`` into each; for every provisioned schema it
inserts a matching ``global_catalog.tenants`` row whose ``target_schema_name``
equals that schema. Hypothesis (≥100 iterations) then draws an **ordered pair of
distinct tenants** from that pool (the order is the resolution order) and, using
the *real* ``resolve_connection`` async context manager so the
``schema_translate_map`` isolation is exercised end to end:

* writes a per-example **unique marker** row into ``chart_of_accounts`` through
  each tenant's resolved connection via the *unqualified* table name (the
  translate map routes it into that tenant's schema);
* asserts via the same resolved connection that an unqualified read of *its own*
  marker is visible while the *other* tenant's marker is invisible — proving the
  read/write boundary holds end to end through the resolver;
* asserts via a separate schema-qualified introspection connection that each
  marker physically landed in its **own** schema and is absent from the other's;
  and
* deletes the markers afterward so no state accumulates across examples
  (``chart_of_accounts`` is freely insertable/deletable and carries no
  append-only trigger, unlike ``events``).

The marker writes happen in the generated order against the shared pool engine,
so isolation is checked across resolution orders and shared connection-pool
state. A single persistent event loop owns the migrations, the engines reused by
every example, and the introspection connection (asyncpg connections and async
engine pools are bound to the loop that created them).

Toolchain resilience: if Docker is unavailable the test is skipped rather than
failed, mirroring the repo's existing DB-backed tests.

**Validates: Requirements 8.3, 8.6**
"""

from __future__ import annotations

import asyncio
import json
import os
import subprocess
import uuid
from collections.abc import Iterator
from dataclasses import dataclass
from pathlib import Path

import pytest
from hypothesis import HealthCheck, given, settings
from hypothesis import strategies as st
from sqlalchemy import func, insert, select
from sqlalchemy.ext.asyncio import create_async_engine

from finops_api.auth import TenantContext
from finops_api.db.config import EngineRegistry
from finops_api.db.connection_resolver import resolve_connection
from finops_api.db.migration_runner import (
    upgrade_global_catalog,
    upgrade_tenant_template,
)
from finops_api.db.tables import chart_of_accounts

# Testcontainers + Docker are optional in constrained environments; skip cleanly
# when either the package or a running Docker daemon is absent.
testcontainers_postgres = pytest.importorskip(
    "testcontainers.postgres",
    reason="testcontainers[postgres] is required for the DB-backed property test",
)
PostgresContainer = testcontainers_postgres.PostgresContainer

import asyncpg  # noqa: E402  (imported after the optional-dependency guard above)

#: Size of the fixed pool of distinct STARTUP_POOL tenant schemas. Drawing an
#: ordered pair of distinct tenants from this pool covers many tenant pairings
#: and both resolution orders while keeping provisioning a one-time cost.
_POOL_SIZE = 5


# ---------------------------------------------------------------------------
# Docker discovery helpers (mirrors test_db_unique_constraints_property.py)
# ---------------------------------------------------------------------------


def _ensure_docker_host() -> None:
    """Resolve the active Docker socket into ``DOCKER_HOST`` when needed."""
    if os.environ.get("DOCKER_HOST"):
        return
    if Path("/var/run/docker.sock").exists():
        return
    try:
        out = subprocess.run(
            ["docker", "context", "inspect"],
            capture_output=True,
            text=True,
            timeout=10,
        )
    except (OSError, subprocess.SubprocessError):
        return
    if out.returncode != 0 or not out.stdout.strip():
        return
    try:
        host = json.loads(out.stdout)[0]["Endpoints"]["docker"]["Host"]
    except (ValueError, KeyError, IndexError, TypeError):
        return
    if host:
        os.environ["DOCKER_HOST"] = host


def _docker_available() -> bool:
    """Return ``True`` if a Docker daemon is reachable, else ``False``."""
    _ensure_docker_host()
    try:
        import docker  # provided transitively by testcontainers
    except Exception:
        return False
    try:
        client = docker.from_env()
        client.ping()
        return True
    except Exception:
        return False


# ---------------------------------------------------------------------------
# Module fixture: one container, catalog + a pool of provisioned tenants
# ---------------------------------------------------------------------------


@dataclass(frozen=True)
class _Tenant:
    """A provisioned STARTUP_POOL tenant: its catalog id and its own schema."""

    tenant_id: uuid.UUID
    schema_name: str


class _DbEnv:
    """A reusable event loop + engines + connection + provisioned tenant pool."""

    def __init__(
        self,
        loop: asyncio.AbstractEventLoop,
        registry: EngineRegistry,
        catalog_engine,
        conn: asyncpg.Connection,
        tenants: list[_Tenant],
    ) -> None:
        self.loop = loop
        self.registry = registry
        self.catalog_engine = catalog_engine
        self.conn = conn
        self.tenants = tenants

    def run(self, coro) -> object:
        """Drive ``coro`` to completion on the persistent loop."""
        return self.loop.run_until_complete(coro)


@pytest.fixture(scope="module")
def db_env() -> Iterator[_DbEnv]:
    """Start PostgreSQL once, provision a tenant pool, yield a live environment.

    A single dedicated event loop owns the migrations, the async engines reused
    by every example's ``resolve_connection`` call, and the asyncpg introspection
    connection. The catalog set is applied once; then ``_POOL_SIZE`` distinct
    tenant schemas are provisioned via ``upgrade_tenant_template`` and a matching
    ``tenants`` row is inserted for each (``tier`` defaults to ``STARTUP_POOL``,
    ``target_schema_name`` equals the schema).
    """
    if not _docker_available():
        pytest.skip("Docker is not available; skipping DB-backed property test")

    with PostgresContainer("postgres:16-alpine") as postgres:
        host = postgres.get_container_host_ip()
        port = str(postgres.get_exposed_port(5432))
        user = postgres.username
        password = postgres.password
        database = postgres.dbname

        async_url = f"postgresql+asyncpg://{user}:{password}@{host}:{port}/{database}"
        raw_dsn = f"postgresql://{user}:{password}@{host}:{port}/{database}"

        loop = asyncio.new_event_loop()

        # One engine reaches the single container; it backs both the catalog
        # lookups and the shared tenant pool (each tenant is isolated by its own
        # schema, not by a distinct engine). Reusing one engine across examples
        # is the "shared engine state" the property must hold isolation under.
        engine = create_async_engine(async_url)
        registry = EngineRegistry(
            global_catalog_engine=engine,
            tenant_pool_engine=engine,
        )

        async def _setup() -> tuple[asyncpg.Connection, list[_Tenant]]:
            await upgrade_global_catalog(engine)

            tenants: list[_Tenant] = []
            # Distinct, SQL-safe schema names for a distinct set of tenants.
            for _ in range(_POOL_SIZE):
                schema = f"t_{uuid.uuid4().hex}"[:63]
                await upgrade_tenant_template(engine, schema)
                tenants.append(_Tenant(tenant_id=uuid.uuid4(), schema_name=schema))

            conn = await asyncpg.connect(raw_dsn)
            # Insert a catalog row per provisioned tenant; tier defaults to
            # STARTUP_POOL and db_connection_string stays NULL (pool routing).
            for t in tenants:
                await conn.execute(
                    """
                    INSERT INTO global_catalog.tenants
                        (id, name, target_schema_name)
                    VALUES ($1, $2, $3)
                    """,
                    t.tenant_id,
                    f"tenant-{t.tenant_id.hex[:8]}",
                    t.schema_name,
                )
            return conn, tenants

        conn, tenants = loop.run_until_complete(_setup())
        env = _DbEnv(loop, registry, engine, conn, tenants)
        try:
            yield env
        finally:
            loop.run_until_complete(conn.close())
            loop.run_until_complete(engine.dispose())
            loop.close()


# ---------------------------------------------------------------------------
# Helpers exercising the REAL resolver end to end
# ---------------------------------------------------------------------------


def _context_for(tenant: _Tenant) -> TenantContext:
    """Build a ``TenantContext`` carrying a tenant's id and schema."""
    return TenantContext(
        user_id=str(uuid.uuid4()),
        tenant_id=str(tenant.tenant_id),
        schema_name=tenant.schema_name,
        scopes=[],
    )


async def _write_marker(env: _DbEnv, tenant: _Tenant, marker: str) -> None:
    """Insert a marker row into ``chart_of_accounts`` via the resolved connection.

    The table name is *unqualified*; the resolver's ``schema_translate_map``
    must route the write into ``tenant``'s own schema.
    """
    async with resolve_connection(env.registry, env.catalog_engine, _context_for(tenant)) as conn:
        await conn.execute(
            insert(chart_of_accounts).values(
                account_number=marker,
                account_name="isolation-marker",
                account_type="ASSET",
            )
        )
        await conn.commit()


async def _count_via_resolved(env: _DbEnv, tenant: _Tenant, marker: str) -> int:
    """Count rows with ``account_number == marker`` through ``tenant``'s connection.

    Uses the *unqualified* table name so the count reflects only what
    ``tenant``'s own schema contains end to end through the resolver.
    """
    stmt = (
        select(func.count())
        .select_from(chart_of_accounts)
        .where(chart_of_accounts.c.account_number == marker)
    )
    async with resolve_connection(env.registry, env.catalog_engine, _context_for(tenant)) as conn:
        result = await conn.execute(stmt)
        return int(result.scalar_one())


async def _count_in_schema(env: _DbEnv, schema: str, marker: str) -> int:
    """Count marker rows physically present in ``schema.chart_of_accounts``."""
    value = await env.conn.fetchval(
        f'SELECT count(*) FROM "{schema}".chart_of_accounts WHERE account_number = $1',
        marker,
    )
    return int(value)


async def _delete_marker(env: _DbEnv, schema: str, marker: str) -> None:
    """Remove a marker row from a specific schema (cleanup between examples)."""
    await env.conn.execute(
        f'DELETE FROM "{schema}".chart_of_accounts WHERE account_number = $1',
        marker,
    )


# ---------------------------------------------------------------------------
# Generators
# ---------------------------------------------------------------------------

# An ordered pair of distinct tenant indices: element 0 is resolved first,
# element 1 second. permutations() guarantees distinctness and covers both
# orders of every pair, so isolation is checked "regardless of resolution order".
_ordered_distinct_pairs = st.permutations(range(_POOL_SIZE)).map(
    lambda perm: (perm[0], perm[1])
)

_HEALTH = [HealthCheck.function_scoped_fixture]


# ---------------------------------------------------------------------------
# Property: a connection resolved for one tenant never reaches the other's schema
# ---------------------------------------------------------------------------


@settings(max_examples=100, deadline=None, suppress_health_check=_HEALTH)
@given(pair=_ordered_distinct_pairs)
def test_tenant_isolation_holds_across_resolutions(
    db_env: _DbEnv, pair: tuple[int, int]
) -> None:
    """Resolved connections route unqualified names to their own schema only (Req 8.3, 8.6)."""
    first_idx, second_idx = pair
    first = db_env.tenants[first_idx]
    second = db_env.tenants[second_idx]
    assert first.tenant_id != second.tenant_id
    assert first.schema_name != second.schema_name

    # Distinguishable marker per tenant for this example.
    marker_first = f"mk1_{uuid.uuid4().hex}"[:31]
    marker_second = f"mk2_{uuid.uuid4().hex}"[:31]

    async def _check() -> None:
        try:
            # Write each tenant's marker through ITS resolved connection, in the
            # generated resolution order, against the shared pool engine.
            await _write_marker(db_env, first, marker_first)
            await _write_marker(db_env, second, marker_second)

            # End-to-end read isolation through the resolver: each tenant sees
            # only its own marker via the unqualified table name and never the
            # other tenant's, regardless of which was resolved first.
            assert await _count_via_resolved(db_env, first, marker_first) == 1
            assert await _count_via_resolved(db_env, first, marker_second) == 0
            assert await _count_via_resolved(db_env, second, marker_second) == 1
            assert await _count_via_resolved(db_env, second, marker_first) == 0

            # Physical placement: each marker landed in its OWN schema only.
            assert await _count_in_schema(db_env, first.schema_name, marker_first) == 1
            assert await _count_in_schema(db_env, second.schema_name, marker_first) == 0
            assert await _count_in_schema(db_env, second.schema_name, marker_second) == 1
            assert await _count_in_schema(db_env, first.schema_name, marker_second) == 0
        finally:
            # Keep the pool clean across examples (no append-only trigger here).
            await _delete_marker(db_env, first.schema_name, marker_first)
            await _delete_marker(db_env, second.schema_name, marker_second)

    db_env.run(_check())
