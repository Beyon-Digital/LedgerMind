"""DB-backed property test for applying the template into an arbitrary schema.

# Feature: data-persistence-foundation, Property 16: Template applies into an arbitrary target schema

**Property:** for any SQL-safe schema name, ``upgrade_tenant_template`` creates
the four ``Tenant_Schema_Template`` tables (``events``, ``chart_of_accounts``,
``projected_ledger_entries``, ``bridge_messages``) inside *that* schema, gives
that schema its own ``alembic_version`` row at the template head, and does so
independently of the ``Global_Catalog`` and of every other tenant schema —
creating schema *B* never disturbs the tables already created in schema *A*, and
the catalog (applied once up front) is left untouched.

This stands up a **real** PostgreSQL via Testcontainers (one container for the
whole module), applies the ``global_catalog`` set once, then drives Hypothesis
(≥100 iterations) over generated SQL-safe schema names. Each generated name is
prefixed with ``t_`` so it can never collide with reserved/system schemas
(``public``, ``pg_*``, ``information_schema``) and always matches the
PostgreSQL identifier grammar ``^[a-z_][a-z0-9_]{0,62}$``.

For every example the test:

* applies ``upgrade_tenant_template`` into the generated schema;
* asserts the four template tables exist in *that* schema;
* asserts a single ``alembic_version`` row exists in *that* schema and equals the
  template set's head revision;
* asserts the ``global_catalog`` schema (tables + its own ``alembic_version``) is
  unchanged — independence from the catalog; and
* asserts the schema created in the *previous* example still holds its four
  tables — independence across tenant schemas.

DDL is idempotent, so generated schemas are simply left in place across examples
(no rollback needed); a repeated name re-applies as a success no-op and still
satisfies every assertion.

Toolchain resilience: if Docker is unavailable the test is skipped rather than
failed, mirroring the repo's existing DB-backed tests.

**Validates: Requirements 2.6**
"""

from __future__ import annotations

import asyncio
import json
import os
import subprocess
from collections.abc import Iterator
from pathlib import Path

import pytest
from hypothesis import HealthCheck, given, settings
from hypothesis import strategies as st
from sqlalchemy.ext.asyncio import create_async_engine

from alembic.config import Config
from alembic.script import ScriptDirectory

from finops_api.db.migration_runner import (
    upgrade_global_catalog,
    upgrade_tenant_template,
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
#: The catalog tables that must remain untouched as tenant schemas are created.
_CATALOG_TABLES = frozenset(
    {"tenants", "users", "tenant_assignments", "internal_dms"}
)
_CATALOG_SCHEMA = "global_catalog"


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


def _tenant_template_head() -> str:
    """Return the head revision of the ``tenant_template`` migration set.

    Built the same way the Migration_Runner builds it: select the
    ``[tenant_template]`` ini section so Alembic reads that set's
    ``script_location`` and resolves its independent version history.
    """
    ini_path = Path(__file__).resolve().parents[1] / "alembic.ini"
    config = Config(str(ini_path), ini_section="tenant_template")
    script = ScriptDirectory.from_config(config)
    head = script.get_current_head()
    assert head is not None, "tenant_template set must declare a head revision"
    return head


# ---------------------------------------------------------------------------
# Module fixture: one container, catalog applied once, one reusable connection
# ---------------------------------------------------------------------------


class _DbEnv:
    """A reusable event loop + async engine + asyncpg connection bound to the DB."""

    def __init__(
        self,
        loop: asyncio.AbstractEventLoop,
        engine,
        conn: asyncpg.Connection,
        template_head: str,
    ) -> None:
        self.loop = loop
        self.engine = engine
        self.conn = conn
        self.template_head = template_head
        #: The schema created by the previous example (independence check).
        self.previous_schema: str | None = None

    def run(self, coro) -> object:
        """Drive ``coro`` to completion on the persistent loop."""
        return self.loop.run_until_complete(coro)


@pytest.fixture(scope="module")
def db_env() -> Iterator[_DbEnv]:
    """Start PostgreSQL once, apply the catalog set, yield a live connection.

    A single dedicated event loop owns the catalog migration, the async engine
    reused by every example's ``upgrade_tenant_template`` call, and the asyncpg
    connection used for introspection. Keeping one loop for the whole module
    avoids the cross-event-loop pitfalls of ``asyncio.run`` per example (asyncpg
    connections and async engine pools are bound to the loop that created them).
    """
    if not _docker_available():
        pytest.skip("Docker is not available; skipping DB-backed property test")

    template_head = _tenant_template_head()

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

        async def _setup() -> asyncpg.Connection:
            # Apply the catalog set once; template sets go in per example. The
            # catalog must remain untouched as arbitrary tenant schemas appear.
            await upgrade_global_catalog(engine)
            return await asyncpg.connect(raw_dsn)

        conn = loop.run_until_complete(_setup())
        env = _DbEnv(loop, engine, conn, template_head)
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


async def _alembic_versions(conn: asyncpg.Connection, schema: str) -> list[str]:
    """Return the ``version_num`` values in ``schema.alembic_version``."""
    rows = await conn.fetch(f'SELECT version_num FROM "{schema}".alembic_version')
    return [r["version_num"] for r in rows]


# ---------------------------------------------------------------------------
# Hypothesis generator: SQL-safe schema names, always prefixed to stay safe
# ---------------------------------------------------------------------------

# A suffix from the identifier grammar; prefixed with ``t_`` at use so the final
# name (a) matches ^[a-z_][a-z0-9_]{0,62}$, (b) is well under 63 bytes, and
# (c) can never be a reserved/system schema (public / pg_* / information_schema).
_schema_suffix = st.from_regex(r"[a-z0-9_]{0,40}", fullmatch=True)

_HEALTH = [HealthCheck.function_scoped_fixture]


# ---------------------------------------------------------------------------
# Property: the template applies independently into any SQL-safe target schema
# ---------------------------------------------------------------------------


@settings(max_examples=100, deadline=None, suppress_health_check=_HEALTH)
@given(suffix=_schema_suffix)
def test_template_applies_into_arbitrary_schema(db_env: _DbEnv, suffix: str) -> None:
    """``upgrade_tenant_template`` builds the template in an arbitrary schema (Req 2.6)."""
    schema = f"t_{suffix}"

    async def _check() -> None:
        conn = db_env.conn

        # Apply the template set into the generated target schema.
        await upgrade_tenant_template(db_env.engine, schema)

        # 1) The four template tables exist in THAT schema.
        tables = await _tables_in_schema(conn, schema)
        assert _TEMPLATE_TABLES.issubset(tables), (
            f"schema {schema!r} is missing template tables: "
            f"{sorted(_TEMPLATE_TABLES - tables)}"
        )

        # 2) THAT schema carries its own alembic_version at the template head.
        versions = await _alembic_versions(conn, schema)
        assert versions == [db_env.template_head], (
            f"schema {schema!r} alembic_version={versions!r}, "
            f"expected exactly [{db_env.template_head!r}]"
        )

        # 3) Independence from the catalog: its tables and version row are intact.
        catalog_tables = await _tables_in_schema(conn, _CATALOG_SCHEMA)
        assert _CATALOG_TABLES.issubset(catalog_tables), (
            "global_catalog lost tables after applying a tenant template: "
            f"{sorted(_CATALOG_TABLES - catalog_tables)}"
        )
        catalog_versions = await _alembic_versions(conn, _CATALOG_SCHEMA)
        assert len(catalog_versions) == 1, (
            f"global_catalog.alembic_version must hold one row, got {catalog_versions!r}"
        )
        # The catalog template tables must NOT have leaked into the catalog schema.
        assert _TEMPLATE_TABLES.isdisjoint(catalog_tables), (
            "template tables leaked into global_catalog: "
            f"{sorted(_TEMPLATE_TABLES & catalog_tables)}"
        )

        # 4) Independence across tenant schemas: the previously created schema
        #    still holds its own four tables and version row, untouched by this
        #    new schema's creation.
        prev = db_env.previous_schema
        if prev is not None and prev != schema:
            prev_tables = await _tables_in_schema(conn, prev)
            assert _TEMPLATE_TABLES.issubset(prev_tables), (
                f"prior schema {prev!r} lost tables after creating {schema!r}: "
                f"{sorted(_TEMPLATE_TABLES - prev_tables)}"
            )
            prev_versions = await _alembic_versions(conn, prev)
            assert prev_versions == [db_env.template_head], (
                f"prior schema {prev!r} alembic_version={prev_versions!r} "
                f"changed after creating {schema!r}"
            )

        db_env.previous_schema = schema

    db_env.run(_check())
