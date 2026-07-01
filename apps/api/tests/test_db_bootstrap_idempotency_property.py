"""DB-backed property test for bootstrap idempotency.

# Feature: data-persistence-foundation, Property 17: Bootstrap is idempotent

**Property:** for any number of consecutive ``bootstrap`` runs against the same
environments, the seed tenant rows and schemas are the *same set with no
duplicates*, and every run after the first exits with a success status and makes
no further changes (Req 10.4).

This stands up a **real** PostgreSQL via Testcontainers (one container for the
whole module) and builds an :class:`~finops_api.db.config.EngineRegistry` whose
``global_catalog_engine`` and ``tenant_pool_engine`` both point at that single
container — so the catalog schema and the seed tenant's pool schema coexist in
one database (Property 17 concerns convergence of the seed state, not physical
separation). Unlike the other DB-backed property tests, the catalog is **not**
applied up front: bootstrapping an *empty* environment is exactly what
:func:`~finops_api.db.provisioning.bootstrap.bootstrap` is responsible for, so
the module fixture leaves the database empty and the first bootstrap run does the
initialization.

Each Hypothesis example (≥100 iterations) generates ``N`` — the number of
consecutive ``bootstrap`` runs in that example — over ``st.integers(1, 5)`` for a
**fixed** ``seed_schema`` (the default ``"tenant_seed"``). The fixed schema is the
whole point: every example targets the *same* environment, so repeated bootstraps
across the whole module must converge to one seed tenant and one seed schema. For
each example the test runs ``bootstrap`` ``N`` times and asserts:

* every run returns ``success`` True;
* the **first** bootstrap run across the whole module may report ``created`` True
  (it initializes the empty environment); every subsequent run — within the same
  example and in all later examples — reports ``created`` False;
* the ``tenant_id`` is stable across every run (the same id is returned each
  time);
* after the runs there is **exactly one** ``tenants`` row with
  ``target_schema_name == seed_schema`` (no duplicates); and
* the seed schema exists and contains the four ``Tenant_Schema_Template`` tables.

A single persistent event loop owns the async engine (reused by every example's
``bootstrap`` call), the registry, and the ``asyncpg`` introspection connection,
avoiding the cross-event-loop pitfalls of ``asyncio.run`` per example (asyncpg
connections and async engine pools are bound to the loop that created them).
Module-scoped mutable state on the fixture tracks (a) whether *any* bootstrap has
run yet — so the "first run may create, the rest must not" invariant is checked
across examples — and (b) the stable seed ``tenant_id``.

Toolchain resilience: if Docker is unavailable the test is skipped rather than
failed, mirroring the repo's existing DB-backed tests.

**Validates: Requirements 10.4**
"""

from __future__ import annotations

import asyncio
import json
import os
import subprocess
from collections.abc import Iterator
from pathlib import Path
from uuid import UUID

import pytest
from hypothesis import HealthCheck, given, settings
from hypothesis import strategies as st
from sqlalchemy.ext.asyncio import create_async_engine

from finops_api.db.config import EngineRegistry
from finops_api.db.provisioning.bootstrap import bootstrap

# Testcontainers + Docker are optional in constrained environments; skip cleanly
# when either the package or a running Docker daemon is absent.
testcontainers_postgres = pytest.importorskip(
    "testcontainers.postgres",
    reason="testcontainers[postgres] is required for the DB-backed property test",
)
PostgresContainer = testcontainers_postgres.PostgresContainer

import asyncpg  # noqa: E402  (imported after the optional-dependency guard above)

#: The fixed seed schema every example targets — the default the routine uses, so
#: all examples converge on the SAME environment (the point of the property).
_SEED_SCHEMA = "tenant_seed"
#: The four canonical Tenant_Schema_Template tables (PRD §2.2).
_TEMPLATE_TABLES = frozenset(
    {"events", "chart_of_accounts", "projected_ledger_entries", "bridge_messages"}
)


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
# Module fixture: one container, EMPTY environment, reusable loop + handles
# ---------------------------------------------------------------------------


class _DbEnv:
    """A reusable event loop + engine + registry + asyncpg connection.

    Also carries the cross-example mutable state needed by the property:
    ``runs_done`` (how many ``bootstrap`` runs have executed in the whole module)
    and ``seed_tenant_id`` (the stable seed id, set on the first run).
    """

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
        self.runs_done = 0
        self.seed_tenant_id: UUID | None = None

    def run(self, coro) -> object:
        """Drive ``coro`` to completion on the persistent loop."""
        return self.loop.run_until_complete(coro)


@pytest.fixture(scope="module")
def db_env() -> Iterator[_DbEnv]:
    """Start PostgreSQL once and yield engine + registry + conn over an EMPTY DB.

    A single dedicated event loop owns the async engine reused by every example's
    ``bootstrap`` call (wired into an ``EngineRegistry`` as *both* the catalog and
    pool engine, per the task) and the asyncpg connection used for introspection.
    The database is intentionally left empty — the first ``bootstrap`` run is what
    applies the catalog and provisions the seed tenant.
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
        # the seed tenant's pool schema coexist in one database for the test.
        registry = EngineRegistry(
            global_catalog_engine=engine, tenant_pool_engine=engine
        )

        async def _setup() -> asyncpg.Connection:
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


async def _seed_tenant_row_count(conn: asyncpg.Connection, schema_name: str) -> int:
    """Return the number of ``tenants`` rows whose target schema is ``schema_name``."""
    return await conn.fetchval(
        "SELECT count(*) FROM global_catalog.tenants "
        "WHERE target_schema_name = $1",
        schema_name,
    )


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


# ---------------------------------------------------------------------------
# Hypothesis generator: number of consecutive bootstrap runs per example
# ---------------------------------------------------------------------------

_HEALTH = [HealthCheck.function_scoped_fixture]


# ---------------------------------------------------------------------------
# Property: any number of consecutive bootstraps converge with no duplicates
# ---------------------------------------------------------------------------


@settings(max_examples=100, deadline=None, suppress_health_check=_HEALTH)
@given(n_runs=st.integers(min_value=1, max_value=5))
def test_bootstrap_is_idempotent(db_env: _DbEnv, n_runs: int) -> None:
    """Consecutive bootstraps converge: one seed tenant, one schema, stable id."""

    async def _check() -> None:
        conn = db_env.conn

        for _ in range(n_runs):
            result = await bootstrap(db_env.registry, seed_schema=_SEED_SCHEMA)

            # Every run must succeed (Req 10.4).
            assert result.success, f"bootstrap run failed: {result.error!r}"
            assert result.schema_name == _SEED_SCHEMA

            if db_env.runs_done == 0:
                # The very first run across the whole module initializes the empty
                # environment, so it is the only run permitted to report created.
                db_env.seed_tenant_id = result.tenant_id
            else:
                # Every subsequent run (this example or a later one) is a no-op.
                assert result.created is False, (
                    "a bootstrap run after the first reported created=True; "
                    "idempotent runs must not create new rows/schemas"
                )

            # The seed tenant id is stable across every run.
            assert result.tenant_id is not None
            assert result.tenant_id == db_env.seed_tenant_id, (
                f"seed tenant_id changed across runs: "
                f"{result.tenant_id} != {db_env.seed_tenant_id}"
            )

            db_env.runs_done += 1

        # After the runs there is EXACTLY ONE seed tenants row (no duplicates).
        count = await _seed_tenant_row_count(conn, _SEED_SCHEMA)
        assert count == 1, (
            f"expected exactly one seed tenants row for schema "
            f"{_SEED_SCHEMA!r}, found {count}"
        )

        # The seed schema exists and carries the four template tables.
        tables = await _tables_in_schema(conn, _SEED_SCHEMA)
        assert _TEMPLATE_TABLES.issubset(tables), (
            f"seed schema {_SEED_SCHEMA!r} missing template tables "
            f"{sorted(_TEMPLATE_TABLES - tables)}; present: {sorted(tables)}"
        )

    db_env.run(_check())
