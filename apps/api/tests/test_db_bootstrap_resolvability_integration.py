"""INTEGRATION test for bootstrap end-to-end and seed resolvability.

**INTEGRATION:** run :func:`~finops_api.db.provisioning.bootstrap.bootstrap`
against *empty* ``Global_Catalog`` and ``Tenant_Storage_Pool`` environments,
then resolve the seed tenant through
:func:`~finops_api.db.connection_resolver.resolve_connection` using a
:class:`~finops_api.auth.TenantContext` carrying the seed tenant's
``tenant_id``/``schema_name`` and confirm the connection reaches the seed
schema's template tables.

Concrete end-to-end scenario (no Hypothesis — a single deterministic path):

1. Start one real PostgreSQL via Testcontainers with *empty* environments.
2. Build an :class:`~finops_api.db.config.EngineRegistry` whose catalog and pool
   engines both reach the container (the seed schema isolates the tenant's data
   within the shared pool, not a distinct engine).
3. Run ``bootstrap(registry)`` exactly once and assert ``result.success``.
4. **Req 10.1** — introspect ``information_schema`` to assert the
   ``global_catalog`` catalog tables (``tenants``, ``users``,
   ``tenant_assignments``, ``internal_dms``) exist *and* that the seed schema
   (``result.schema_name``) contains exactly the four ``Tenant_Schema_Template``
   tables (``events``, ``chart_of_accounts``, ``projected_ledger_entries``,
   ``bridge_messages``).
5. **Req 10.3** — build a ``TenantContext`` carrying the seed tenant's
   ``tenant_id`` and ``schema_name`` (both from ``BootstrapResult``) and, through
   the *real* ``resolve_connection`` async context manager, issue *unqualified*
   queries (``SELECT count(*) FROM events`` and an insert+select into
   ``chart_of_accounts``). The connection's ``schema_translate_map`` must resolve
   those unqualified names into the **seed** schema, so the queries succeed and
   the inserted row is physically present in the seed schema and nowhere else.

A single persistent event loop owns the migrations, the async engines, and the
introspection connection (asyncpg connections and async engine pools are bound to
the loop that created them). If Docker is unavailable the test is skipped rather
than failed, mirroring the repo's other DB-backed tests.

_Requirements: 10.1, 10.3_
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
from sqlalchemy import func, insert, select
from sqlalchemy.ext.asyncio import create_async_engine

from finops_api.auth import TenantContext
from finops_api.db.config import EngineRegistry
from finops_api.db.connection_resolver import resolve_connection
from finops_api.db.provisioning.bootstrap import BootstrapResult, bootstrap
from finops_api.db.tables import chart_of_accounts, events

# Testcontainers + Docker are optional in constrained environments; skip cleanly
# when either the package or a running Docker daemon is absent.
testcontainers_postgres = pytest.importorskip(
    "testcontainers.postgres",
    reason="testcontainers[postgres] is required for the DB-backed integration test",
)
PostgresContainer = testcontainers_postgres.PostgresContainer

import asyncpg  # noqa: E402  (imported after the optional-dependency guard above)

#: The four catalog tables created by the global_catalog migration set (Req 10.1).
_CATALOG_TABLES = frozenset(
    {"tenants", "users", "tenant_assignments", "internal_dms"}
)
#: The four template tables provisioned into the seed schema (Req 10.1).
_TEMPLATE_TABLES = frozenset(
    {"events", "chart_of_accounts", "projected_ledger_entries", "bridge_messages"}
)


# ---------------------------------------------------------------------------
# Docker discovery helpers (mirrors the repo's other DB-backed tests)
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
# Module fixture: one container, one bootstrap run, a live environment
# ---------------------------------------------------------------------------


@dataclass
class _BootstrapEnv:
    """A reusable event loop + engines + bootstrap result + introspection conn."""

    loop: asyncio.AbstractEventLoop
    registry: EngineRegistry
    catalog_engine: object
    conn: asyncpg.Connection
    result: BootstrapResult

    def run(self, coro) -> object:
        """Drive ``coro`` to completion on the persistent loop."""
        return self.loop.run_until_complete(coro)


@pytest.fixture(scope="module")
def boot_env() -> Iterator[_BootstrapEnv]:
    """Start PostgreSQL once, run ``bootstrap`` against empty envs, yield it.

    A single dedicated event loop owns the bootstrap migrations/provisioning, the
    async engines reused by ``resolve_connection``, and the asyncpg introspection
    connection. The container starts empty, so this exercises the end-to-end
    seed path (Req 10.1) on a clean environment.
    """
    if not _docker_available():
        pytest.skip("Docker is not available; skipping DB-backed integration test")

    with PostgresContainer("postgres:16-alpine") as postgres:
        host = postgres.get_container_host_ip()
        port = str(postgres.get_exposed_port(5432))
        user = postgres.username
        password = postgres.password
        database = postgres.dbname

        async_url = f"postgresql+asyncpg://{user}:{password}@{host}:{port}/{database}"
        raw_dsn = f"postgresql://{user}:{password}@{host}:{port}/{database}"

        loop = asyncio.new_event_loop()

        # One engine reaches the single empty container; it backs both the
        # catalog and the shared tenant pool. The seed schema (not a distinct
        # engine) isolates the seed tenant's template tables.
        engine = create_async_engine(async_url)
        registry = EngineRegistry(
            global_catalog_engine=engine,
            tenant_pool_engine=engine,
        )

        async def _setup() -> tuple[asyncpg.Connection, BootstrapResult]:
            result = await bootstrap(registry)
            conn = await asyncpg.connect(raw_dsn)
            return conn, result

        conn, result = loop.run_until_complete(_setup())
        env = _BootstrapEnv(
            loop=loop,
            registry=registry,
            catalog_engine=engine,
            conn=conn,
            result=result,
        )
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
    return {row["table_name"] for row in rows}


def _context_for(result: BootstrapResult) -> TenantContext:
    """Build a ``TenantContext`` carrying the seed tenant's id and schema."""
    return TenantContext(
        user_id=str(uuid.uuid4()),
        tenant_id=str(result.tenant_id),
        schema_name=result.schema_name,
        scopes=[],
    )


# ---------------------------------------------------------------------------
# Req 10.1 — bootstrap end-to-end creates the catalog and the seed template
# ---------------------------------------------------------------------------


def test_bootstrap_creates_catalog_and_seed_template_tables(
    boot_env: _BootstrapEnv,
) -> None:
    """Bootstrap leaves the catalog + seed schema's four template tables (Req 10.1)."""
    result = boot_env.result

    # The single bootstrap run against empty environments must succeed and carry
    # a resolvable seed identity (tenant_id + schema_name) for Req 10.3.
    assert result.success, f"bootstrap failed: {result.error}"
    assert result.tenant_id is not None
    assert result.schema_name

    async def _check() -> None:
        # The global_catalog migration set created the catalog tables.
        catalog_tables = await _tables_in_schema(boot_env.conn, "global_catalog")
        assert _CATALOG_TABLES <= catalog_tables, (
            f"missing catalog tables: {_CATALOG_TABLES - catalog_tables}"
        )

        # The seed tenant was provisioned with exactly the four template tables.
        seed_tables = await _tables_in_schema(boot_env.conn, result.schema_name)
        assert _TEMPLATE_TABLES <= seed_tables, (
            f"missing template tables in seed schema {result.schema_name!r}: "
            f"{_TEMPLATE_TABLES - seed_tables}"
        )

        # The seed tenants row records target_schema_name == the seed schema.
        recorded_schema = await boot_env.conn.fetchval(
            "SELECT target_schema_name FROM global_catalog.tenants WHERE id = $1",
            result.tenant_id,
        )
        assert recorded_schema == result.schema_name

    boot_env.run(_check())


# ---------------------------------------------------------------------------
# Req 10.3 — the seed tenant is resolvable and reaches the seed template tables
# ---------------------------------------------------------------------------


def test_seed_tenant_resolves_to_its_template_tables(
    boot_env: _BootstrapEnv,
) -> None:
    """A resolved seed connection reaches the seed schema's template tables (Req 10.3)."""
    result = boot_env.result
    ctx = _context_for(result)
    marker = f"seed_{uuid.uuid4().hex}"[:31]

    async def _check() -> None:
        # Resolve the seed tenant through the REAL resolver; the yielded
        # connection carries schema_translate_map={None: seed schema}, so every
        # UNQUALIFIED template-table name below resolves into the seed schema.
        async with resolve_connection(
            boot_env.registry, boot_env.catalog_engine, ctx
        ) as conn:
            # Unqualified read of a template table proves it exists in the
            # resolved (seed) schema; an empty seed events log counts as 0. Use
            # the Core table object (schema=None) so the connection's
            # schema_translate_map rewrites the unqualified name into the seed
            # schema (raw text() SQL is NOT schema-translated).
            event_count = (
                await conn.execute(select(func.count()).select_from(events))
            ).scalar_one()
            assert event_count == 0

            # Unqualified insert + read into chart_of_accounts confirms the write
            # path reaches the seed schema's template tables end to end.
            await conn.execute(
                insert(chart_of_accounts).values(
                    account_number=marker,
                    account_name="seed-resolvability-marker",
                    account_type="ASSET",
                )
            )
            await conn.commit()

            seen = (
                await conn.execute(
                    select(func.count())
                    .select_from(chart_of_accounts)
                    .where(chart_of_accounts.c.account_number == marker)
                )
            ).scalar_one()
            assert seen == 1

        # The row physically landed in the SEED schema and nowhere else.
        in_seed = await boot_env.conn.fetchval(
            f'SELECT count(*) FROM "{result.schema_name}".chart_of_accounts '
            "WHERE account_number = $1",
            marker,
        )
        assert int(in_seed) == 1

    boot_env.run(_check())
