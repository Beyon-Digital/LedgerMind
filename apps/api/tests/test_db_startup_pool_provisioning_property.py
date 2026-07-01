"""DB-backed property test for startup-pool provisioning completeness.

# Feature: data-persistence-foundation, Property 7: Startup-pool provisioning establishes the full template

**Property:** for any SQL-safe schema name not already present,
``provision_startup_pool_tenant`` creates the schema containing *exactly* the
four ``Tenant_Schema_Template`` tables (``events``, ``chart_of_accounts``,
``projected_ledger_entries``, ``bridge_messages``) — with their declared
constraints, indexes, and the append-only ``events_append_only`` trigger — and
leaves the tenant's ``tenants.db_connection_string`` NULL so the tenant routes
to the shared ``Tenant_Storage_Pool`` (Req 6.1, 6.2, 6.3).

This stands up a **real** PostgreSQL via Testcontainers (one container for the
whole module), applies the ``global_catalog`` set once, builds an
:class:`~finops_api.db.config.EngineRegistry` whose ``global_catalog_engine`` and
``tenant_pool_engine`` both point at that single container, then drives
Hypothesis (≥100 iterations) over generated SQL-safe schema names.

Each generated name is prefixed with ``t_`` and carries a fresh ``uuid4`` hex
suffix, so it (a) matches the PostgreSQL identifier grammar
``^[a-z_][a-z0-9_]{0,62}$``, (b) stays well under 63 bytes, (c) can never be a
reserved/system schema (``public`` / ``pg_*`` / ``information_schema``), and
(d) is **fresh** — never already present — satisfying the property's
precondition. A fresh ``tenant_id`` (also ``uuid4``) is inserted into
``global_catalog.tenants`` per example before provisioning.

For every example the test:

* inserts a ``STARTUP_POOL`` ``tenants`` row whose ``target_schema_name`` equals
  the generated schema;
* calls ``provision_startup_pool_tenant`` and asserts ``result.success`` is True;
* asserts the schema contains **exactly** the four template tables (ignoring the
  per-target ``alembic_version`` bookkeeping table);
* asserts the named constraint ``unique_aggregate_version`` and the named
  indexes ``idx_events_search`` / ``idx_ledger_accounts`` exist in that schema;
* asserts the append-only ``events_append_only`` trigger exists on ``events``;
  and
* asserts the tenant row's ``db_connection_string`` is NULL (Req 6.3).

A single persistent event loop owns the async engine (reused by every example's
``provision_startup_pool_tenant`` call) and the ``asyncpg`` introspection
connection, avoiding the cross-event-loop pitfalls of ``asyncio.run`` per
example (asyncpg connections and async engine pools are bound to the loop that
created them). DDL is idempotent and every schema/tenant is fresh, so examples
simply accrete in the container with no rollback needed.

Toolchain resilience: if Docker is unavailable the test is skipped rather than
failed, mirroring the repo's existing DB-backed tests.

**Validates: Requirements 6.1, 6.2, 6.3**
"""

from __future__ import annotations

import asyncio
import json
import os
import subprocess
from collections.abc import Iterator
from pathlib import Path
from uuid import UUID, uuid4

import pytest
from hypothesis import HealthCheck, given, settings
from hypothesis import strategies as st
from sqlalchemy.ext.asyncio import create_async_engine

from finops_api.db.config import EngineRegistry
from finops_api.db.migration_runner import upgrade_global_catalog
from finops_api.db.provisioning.schema_provisioner import (
    provision_startup_pool_tenant,
)

# Testcontainers + Docker are optional in constrained environments; skip cleanly
# when either the package or a running Docker daemon is absent.
testcontainers_postgres = pytest.importorskip(
    "testcontainers.postgres",
    reason="testcontainers[postgres] is required for the DB-backed property test",
)
PostgresContainer = testcontainers_postgres.PostgresContainer

import asyncpg  # noqa: E402  (imported after the optional-dependency guard above)

#: The four canonical Tenant_Schema_Template tables (PRD §2.2).
_TEMPLATE_TABLES = frozenset(
    {"events", "chart_of_accounts", "projected_ledger_entries", "bridge_messages"}
)
#: Per-target Alembic bookkeeping table that also lives in the tenant schema; it
#: is not a template domain table and is excluded from the "exactly four" check.
_ALEMBIC_TABLE = "alembic_version"
#: The named constraint the template declares on the events log (Req 4.2 / 6.2).
_TEMPLATE_CONSTRAINT = "unique_aggregate_version"
#: The named indexes the template creates (Req 4.4 / 6.2).
_TEMPLATE_INDEXES = frozenset({"idx_events_search", "idx_ledger_accounts"})
#: The append-only trigger installed on events (Req 5 / 6.2).
_APPEND_ONLY_TRIGGER = "events_append_only"
_CATALOG_SCHEMA = "global_catalog"


# ---------------------------------------------------------------------------
# Docker discovery helpers (mirrors the repo's existing DB-backed tests)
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
# Module fixture: one container, catalog applied once, reusable loop + handles
# ---------------------------------------------------------------------------


class _DbEnv:
    """A reusable event loop + engine + registry + asyncpg connection."""

    def __init__(
        self,
        loop: asyncio.AbstractEventLoop,
        engine,
        registry: EngineRegistry,
        conn: asyncpg.Connection,
    ) -> None:
        self.loop = loop
        self.engine = engine
        self.registry = registry
        self.conn = conn

    def run(self, coro) -> object:
        """Drive ``coro`` to completion on the persistent loop."""
        return self.loop.run_until_complete(coro)


@pytest.fixture(scope="module")
def db_env() -> Iterator[_DbEnv]:
    """Start PostgreSQL once, apply the catalog, yield engine + registry + conn.

    A single dedicated event loop owns the catalog migration, the async engine
    reused by every example's ``provision_startup_pool_tenant`` call (wired into
    an ``EngineRegistry`` as *both* the catalog and pool engine, per the task),
    and the asyncpg connection used for introspection.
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
        engine = create_async_engine(async_url)
        # Both base engines point at the single container: the catalog schema and
        # the tenant pool schemas coexist in one database for the test (Req 6.x
        # concerns the schema/template/routing, not physical separation).
        registry = EngineRegistry(
            global_catalog_engine=engine, tenant_pool_engine=engine
        )

        async def _setup() -> asyncpg.Connection:
            await upgrade_global_catalog(engine)
            return await asyncpg.connect(raw_dsn)

        conn = loop.run_until_complete(_setup())
        env = _DbEnv(loop, engine, registry, conn)
        try:
            yield env
        finally:
            loop.run_until_complete(conn.close())
            loop.run_until_complete(engine.dispose())
            loop.close()


# ---------------------------------------------------------------------------
# Introspection helpers
# ---------------------------------------------------------------------------


async def _tables_in_schema(conn: asyncpg.Connection, schema: str) -> set[str]:
    """Return the set of base table names present in ``schema``."""
    rows = await conn.fetch(
        """
        SELECT table_name
        FROM information_schema.tables
        WHERE table_schema = $1 AND table_type = 'BASE TABLE'
        """,
        schema,
    )
    return {r["table_name"] for r in rows}


async def _constraints_in_schema(conn: asyncpg.Connection, schema: str) -> set[str]:
    """Return the set of constraint names declared in ``schema``."""
    rows = await conn.fetch(
        """
        SELECT con.conname
        FROM pg_constraint con
        JOIN pg_namespace n ON n.oid = con.connamespace
        WHERE n.nspname = $1
        """,
        schema,
    )
    return {r["conname"] for r in rows}


async def _indexes_in_schema(conn: asyncpg.Connection, schema: str) -> set[str]:
    """Return the set of index names present in ``schema``."""
    rows = await conn.fetch(
        "SELECT indexname FROM pg_indexes WHERE schemaname = $1",
        schema,
    )
    return {r["indexname"] for r in rows}


async def _triggers_on_events(conn: asyncpg.Connection, schema: str) -> set[str]:
    """Return the set of (non-internal) trigger names on ``schema.events``."""
    rows = await conn.fetch(
        """
        SELECT t.tgname
        FROM pg_trigger t
        JOIN pg_class c ON c.oid = t.tgrelid
        JOIN pg_namespace n ON n.oid = c.relnamespace
        WHERE n.nspname = $1 AND c.relname = 'events' AND NOT t.tgisinternal
        """,
        schema,
    )
    return {r["tgname"] for r in rows}


# ---------------------------------------------------------------------------
# Hypothesis generator: SQL-safe schema suffixes (uuid hex appended for freshness)
# ---------------------------------------------------------------------------

# A suffix from the identifier grammar; the final name is built as
# ``t_<suffix>_<uuid4hex>`` so it matches ^[a-z_][a-z0-9_]{0,62}$, stays under 63
# bytes (2 + 20 + 1 + 32 = 55 max), can never be a reserved/system schema, and is
# guaranteed fresh by the uuid suffix.
_schema_suffix = st.from_regex(r"[a-z0-9_]{0,20}", fullmatch=True)

_HEALTH = [HealthCheck.function_scoped_fixture]


# ---------------------------------------------------------------------------
# Property: startup-pool provisioning establishes the full template
# ---------------------------------------------------------------------------


@settings(max_examples=100, deadline=None, suppress_health_check=_HEALTH)
@given(suffix=_schema_suffix)
def test_startup_pool_provisioning_establishes_full_template(
    db_env: _DbEnv, suffix: str
) -> None:
    """Provisioning a fresh startup-pool tenant builds the full template (Req 6.1-6.3)."""
    schema = f"t_{suffix}_{uuid4().hex}"
    tenant_id: UUID = uuid4()

    async def _check() -> None:
        conn = db_env.conn

        # Seed a fresh STARTUP_POOL tenant row the provisioner will mark provisioned.
        await conn.execute(
            "INSERT INTO global_catalog.tenants "
            "(id, name, tier, target_schema_name) "
            "VALUES ($1, $2, 'STARTUP_POOL', $3)",
            tenant_id,
            f"tenant-{schema}",
            schema,
        )

        # Provision the startup-pool tenant into the fresh schema.
        result = await provision_startup_pool_tenant(
            db_env.registry,
            db_env.engine,
            tenant_id=tenant_id,
            schema_name=schema,
        )
        assert result.success, (
            f"provisioning {schema!r} failed: {result.error!r}"
        )

        # 1) The schema contains EXACTLY the four template tables (ignoring the
        #    per-target alembic_version bookkeeping table).
        tables = await _tables_in_schema(conn, schema)
        domain_tables = tables - {_ALEMBIC_TABLE}
        assert domain_tables == _TEMPLATE_TABLES, (
            f"schema {schema!r} domain tables {sorted(domain_tables)} != "
            f"exactly {sorted(_TEMPLATE_TABLES)}"
        )

        # 2) The declared unique constraint on the events log exists.
        constraints = await _constraints_in_schema(conn, schema)
        assert _TEMPLATE_CONSTRAINT in constraints, (
            f"schema {schema!r} missing constraint {_TEMPLATE_CONSTRAINT!r}; "
            f"present: {sorted(constraints)}"
        )

        # 3) The named template indexes exist in that schema.
        indexes = await _indexes_in_schema(conn, schema)
        assert _TEMPLATE_INDEXES.issubset(indexes), (
            f"schema {schema!r} missing indexes "
            f"{sorted(_TEMPLATE_INDEXES - indexes)}"
        )

        # 4) The append-only trigger guards the events table.
        triggers = await _triggers_on_events(conn, schema)
        assert _APPEND_ONLY_TRIGGER in triggers, (
            f"schema {schema!r} events table missing trigger "
            f"{_APPEND_ONLY_TRIGGER!r}; present: {sorted(triggers)}"
        )

        # 5) db_connection_string is left NULL — the tenant routes to the pool
        #    (Req 6.3).
        dcs = await conn.fetchval(
            "SELECT db_connection_string FROM global_catalog.tenants WHERE id = $1",
            tenant_id,
        )
        assert dcs is None, (
            f"tenant {tenant_id} db_connection_string should be NULL, got {dcs!r}"
        )

    db_env.run(_check())
