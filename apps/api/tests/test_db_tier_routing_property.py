"""DB-backed property test for tier-driven connection routing.

# Feature: data-persistence-foundation, Property 10: Tier-driven routing selects the correct target

**Property:** for any tenant row stored in the ``Global_Catalog``,
``resolve_connection`` routes to the correct target *solely* from that row's
stored ``tier`` and routing fields:

    ∀ tenant row r:
        r.tier = STARTUP_POOL ⇒
            resolve(r) → engine = registry.tenant_pool_engine
                       ∧ schema_name = r.target_schema_name
                       ∧ a yielded connection carries
                         schema_translate_map = {None: r.target_schema_name}
        r.tier = ENTERPRISE_SILO ∧ r.db_connection_string ≠ ∅ ⇒
            resolve(r) → engine = registry.silo_engine(r.db_connection_string)
                       ∧ schema_name = None

This stands up a **real** PostgreSQL via Testcontainers (one container for the
whole module), applies the ``global_catalog`` set once so
``global_catalog.tenants`` exists, and builds an :class:`EngineRegistry` whose
two base engines point at that container plus the per-DSN silo cache. Hypothesis
(≥100 iterations) then generates tenant rows of both tiers:

* ``STARTUP_POOL`` — a SQL-safe ``target_schema_name`` (prefixed ``t_`` so it
  always matches ``^[a-z_][a-z0-9_]{0,62}$`` and never collides with a system
  schema), with ``db_connection_string`` left NULL.
* ``ENTERPRISE_SILO`` — a non-empty ``db_connection_string`` (a valid
  ``postgresql+asyncpg`` DSN pointing back at the same container database, so the
  silo engine the registry builds is genuinely connectable).

For each example the row is inserted into ``global_catalog.tenants`` (a fresh
UUID per example, deleted afterwards so the catalog stays clean), then the
routing target is asserted via :func:`_resolve_target` — comparing **engine
identity** and **schema name** without opening a real silo connection. A
separate deterministic test additionally opens a *real* ``resolve_connection``
for a ``STARTUP_POOL`` tenant and confirms the yielded connection carries
``schema_translate_map = {None: target_schema_name}``.

A single dedicated event loop owns the async engine, the reusable asyncpg
connection (used to insert/clean up catalog rows), and every resolution, so the
asyncpg connection and the engine pool stay bound to one loop across examples.

Toolchain resilience: if Docker is unavailable the test is skipped rather than
failed, mirroring the repo's other DB-backed property tests.

**Validates: Requirements 8.1, 8.2**
"""

from __future__ import annotations

import asyncio
import json
import os
import subprocess
import uuid
from collections.abc import Iterator
from pathlib import Path

import pytest
from hypothesis import HealthCheck, given, settings
from hypothesis import strategies as st
from sqlalchemy.ext.asyncio import create_async_engine

from finops_api.auth import TenantContext
from finops_api.db.config import EngineRegistry
from finops_api.db.connection_resolver import _resolve_target, resolve_connection
from finops_api.db.migration_runner import upgrade_global_catalog

# Testcontainers + Docker are optional in constrained environments; skip cleanly
# when either the package or a running Docker daemon is absent.
testcontainers_postgres = pytest.importorskip(
    "testcontainers.postgres",
    reason="testcontainers[postgres] is required for the DB-backed property test",
)
PostgresContainer = testcontainers_postgres.PostgresContainer

import asyncpg  # noqa: E402  (imported after the optional-dependency guard above)

_STARTUP_POOL = "STARTUP_POOL"
_ENTERPRISE_SILO = "ENTERPRISE_SILO"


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
# Module fixture: one container, catalog applied once, a registry + connection
# ---------------------------------------------------------------------------


class _DbEnv:
    """A reusable event loop + async engine + registry + asyncpg connection.

    ``engine`` doubles as both the ``Global_Catalog`` engine (the resolver reads
    the tenant row through it) and the ``tenant_pool_engine`` on the registry —
    both point at the single test container. ``silo_dsn`` is a valid async DSN
    pointing back at that same container, so ``registry.silo_engine(silo_dsn)``
    builds a genuinely connectable engine.
    """

    def __init__(
        self,
        loop: asyncio.AbstractEventLoop,
        engine,
        registry: EngineRegistry,
        conn: asyncpg.Connection,
        silo_dsn: str,
    ) -> None:
        self.loop = loop
        self.engine = engine
        self.registry = registry
        self.conn = conn
        self.silo_dsn = silo_dsn

    def run(self, coro) -> object:
        """Drive ``coro`` to completion on the persistent loop."""
        return self.loop.run_until_complete(coro)


@pytest.fixture(scope="module")
def db_env() -> Iterator[_DbEnv]:
    """Start PostgreSQL once, apply the catalog set, yield a registry + conn."""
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
        # A valid silo DSN pointing back at the same container database, so the
        # registry's silo engine is genuinely connectable (routing only needs
        # engine identity, but a real DSN keeps the scenario faithful).
        silo_dsn = async_url

        loop = asyncio.new_event_loop()

        engine = create_async_engine(async_url)
        registry = EngineRegistry(
            global_catalog_engine=engine,
            tenant_pool_engine=engine,
        )

        async def _setup() -> asyncpg.Connection:
            # Apply the catalog set so global_catalog.tenants (and the tenant_tier
            # enum) exist for the inserts each example performs.
            await upgrade_global_catalog(engine)
            return await asyncpg.connect(raw_dsn)

        conn = loop.run_until_complete(_setup())
        env = _DbEnv(loop, engine, registry, conn, silo_dsn)
        try:
            yield env
        finally:
            loop.run_until_complete(conn.close())
            loop.run_until_complete(registry.dispose_all())
            loop.close()


# ---------------------------------------------------------------------------
# Catalog row helpers
# ---------------------------------------------------------------------------


async def _insert_tenant(
    conn: asyncpg.Connection,
    *,
    tenant_id: uuid.UUID,
    tier: str,
    target_schema_name: str,
    db_connection_string: str | None,
) -> None:
    """Insert one ``global_catalog.tenants`` row (autocommitted, visible to all)."""
    await conn.execute(
        """
        INSERT INTO global_catalog.tenants
            (id, name, tier, db_connection_string, target_schema_name)
        VALUES ($1, $2, $3::global_catalog.tenant_tier, $4, $5)
        """,
        tenant_id,
        "Acme",
        tier,
        db_connection_string,
        target_schema_name,
    )


async def _delete_tenant(conn: asyncpg.Connection, tenant_id: uuid.UUID) -> None:
    """Remove the tenant row so the catalog stays clean across examples."""
    await conn.execute(
        "DELETE FROM global_catalog.tenants WHERE id = $1", tenant_id
    )


def _make_ctx(tenant_id: uuid.UUID) -> TenantContext:
    """Build a validated-shape context carrying the tenant id under test."""
    return TenantContext(
        user_id=str(uuid.uuid4()),
        tenant_id=str(tenant_id),
        # schema_name on the context is deliberately unrelated to routing; the
        # resolver uses only the stored row.
        schema_name="ctx_schema_ignored",
        scopes=["read"],
    )


# ---------------------------------------------------------------------------
# Generators: a SQL-safe schema suffix, always prefixed ``t_`` at use
# ---------------------------------------------------------------------------

_schema_suffix = st.from_regex(r"[a-z0-9_]{0,40}", fullmatch=True)
_HEALTH = [HealthCheck.function_scoped_fixture]


# ---------------------------------------------------------------------------
# Property: STARTUP_POOL rows route to the pool engine + stored schema
# ---------------------------------------------------------------------------


@settings(max_examples=100, deadline=None, suppress_health_check=_HEALTH)
@given(suffix=_schema_suffix)
def test_startup_pool_routes_to_pool_engine(db_env: _DbEnv, suffix: str) -> None:
    """A STARTUP_POOL tenant routes to ``tenant_pool_engine`` + its schema (Req 8.1)."""
    schema = f"t_{suffix}"
    tenant_id = uuid.uuid4()

    async def _check() -> None:
        await _insert_tenant(
            db_env.conn,
            tenant_id=tenant_id,
            tier=_STARTUP_POOL,
            target_schema_name=schema,
            db_connection_string=None,
        )
        try:
            resolved = await _resolve_target(
                db_env.registry, db_env.engine, _make_ctx(tenant_id)
            )
            # Routes to the shared pool engine (by identity) ...
            assert resolved.engine is db_env.registry.tenant_pool_engine
            # ... scoped to the STORED target_schema_name and no other.
            assert resolved.schema_name == schema
        finally:
            await _delete_tenant(db_env.conn, tenant_id)

    db_env.run(_check())


# ---------------------------------------------------------------------------
# Property: ENTERPRISE_SILO rows with a DSN route to that DSN's silo engine
# ---------------------------------------------------------------------------


@settings(max_examples=100, deadline=None, suppress_health_check=_HEALTH)
@given(suffix=_schema_suffix)
def test_enterprise_silo_routes_to_silo_engine(db_env: _DbEnv, suffix: str) -> None:
    """An ENTERPRISE_SILO tenant with a DSN routes to ``silo_engine(dsn)`` (Req 8.2)."""
    # target_schema_name is NOT NULL in the catalog; a silo tenant ignores it for
    # routing, so any SQL-safe value proves it never leaks into the target.
    schema = f"t_{suffix}"
    tenant_id = uuid.uuid4()
    dsn = db_env.silo_dsn

    async def _check() -> None:
        await _insert_tenant(
            db_env.conn,
            tenant_id=tenant_id,
            tier=_ENTERPRISE_SILO,
            target_schema_name=schema,
            db_connection_string=dsn,
        )
        try:
            resolved = await _resolve_target(
                db_env.registry, db_env.engine, _make_ctx(tenant_id)
            )
            # Routes to the cached per-DSN silo engine (same instance the
            # registry hands out for this DSN) ...
            assert resolved.engine is db_env.registry.silo_engine(dsn)
            # ... with no schema scoping (silo tables live in public).
            assert resolved.schema_name is None
        finally:
            await _delete_tenant(db_env.conn, tenant_id)

    db_env.run(_check())


# ---------------------------------------------------------------------------
# Concrete open: a real STARTUP_POOL resolution applies the schema_translate_map
# ---------------------------------------------------------------------------


def test_startup_pool_connection_applies_schema_translate_map(db_env: _DbEnv) -> None:
    """A real ``resolve_connection`` open carries ``{None: schema}`` (Req 8.1).

    Anchors the property with one genuine connection open: the yielded pool
    connection must apply ``schema_translate_map = {None: target_schema_name}``
    so unqualified template names resolve into that tenant's schema and no other.
    """
    schema = "t_translate_map_check"
    tenant_id = uuid.uuid4()

    async def _check() -> None:
        await _insert_tenant(
            db_env.conn,
            tenant_id=tenant_id,
            tier=_STARTUP_POOL,
            target_schema_name=schema,
            db_connection_string=None,
        )
        try:
            async with resolve_connection(
                db_env.registry, db_env.engine, _make_ctx(tenant_id)
            ) as connection:
                # The branched connection carries the per-tenant translate map;
                # read it off the underlying sync connection.
                options = connection.sync_connection.get_execution_options()
                assert options.get("schema_translate_map") == {None: schema}
        finally:
            await _delete_tenant(db_env.conn, tenant_id)

    db_env.run(_check())
