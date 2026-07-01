"""DB-backed property test for deterministic catalog migration across targets.

# Feature: data-persistence-foundation, Property 8: Catalog migration is deterministic across targets

**Property:** applying the ``global_catalog`` migration set to two *independent*
empty databases produces **structurally identical** schemas — equal sets of
tables, equal columns (name, type, nullability, default, length), equal enum
labels for ``tenant_tier`` and ``user_role``, equal constraints
(PRIMARY KEY / UNIQUE / FOREIGN KEY names + ordered columns), and equal indexes
(name + definition).

This stands up a **real** PostgreSQL via Testcontainers (one container for the
whole module). For each Hypothesis example it provisions *two fresh, empty*
databases with random unique names — ``CREATE DATABASE`` is issued over a raw
asyncpg connection because it cannot run inside a transaction block (mirroring
``_create_databases`` in ``test_db_connection_handles_integration.py``). The
``global_catalog`` set is applied to each database through the production
:func:`finops_api.db.migration_runner.upgrade_global_catalog`, both schemas are
introspected from ``information_schema``/``pg_catalog`` into a canonical
structure dict, and the two dicts are asserted equal. The two databases are then
dropped (``WITH (FORCE)``) so state never accumulates across examples.

Because the migration is deterministic, the Hypothesis "input" is principally
the pair of random database names — which is the point: the property is about
*reproducibility across independent targets*, so the names being the only
varying input is correct and sufficient.

Toolchain resilience: if Docker is unavailable the test is skipped rather than
failed, mirroring the repo's existing DB-backed tests.

**Validates: Requirements 9.3**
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

from finops_api.db.migration_runner import upgrade_global_catalog

# Testcontainers + Docker are optional in constrained environments; skip cleanly
# when either the package or a running Docker daemon is absent.
testcontainers_postgres = pytest.importorskip(
    "testcontainers.postgres",
    reason="testcontainers[postgres] is required for the DB-backed property test",
)
PostgresContainer = testcontainers_postgres.PostgresContainer

import asyncpg  # noqa: E402  (imported after the optional-dependency guard above)

#: The fixed schema the ``global_catalog`` migration set materializes (PRD §2.1).
_SCHEMA = "global_catalog"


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
# Module fixture: one container + one persistent event loop
# ---------------------------------------------------------------------------


class _DbEnv:
    """A reusable event loop + the container's connection parameters.

    The persistent loop owns every async engine and asyncpg connection created
    per example — async engine pools and asyncpg connections are bound to the
    loop that created them, so driving them all on one loop avoids the
    cross-event-loop pitfalls of ``asyncio.run`` per example.
    """

    def __init__(
        self,
        loop: asyncio.AbstractEventLoop,
        host: str,
        port: str,
        user: str,
        password: str,
        admin_db: str,
    ) -> None:
        self.loop = loop
        self.host = host
        self.port = port
        self.user = user
        self.password = password
        self.admin_db = admin_db

    def admin_dsn(self) -> str:
        """Raw DSN to the container's default (admin) database."""
        return (
            f"postgresql://{self.user}:{self.password}"
            f"@{self.host}:{self.port}/{self.admin_db}"
        )

    def async_url(self, database: str) -> str:
        """SQLAlchemy asyncpg URL bound to ``database``."""
        return (
            f"postgresql+asyncpg://{self.user}:{self.password}"
            f"@{self.host}:{self.port}/{database}"
        )

    def raw_dsn(self, database: str) -> str:
        """Raw asyncpg DSN bound to ``database`` (for introspection)."""
        return (
            f"postgresql://{self.user}:{self.password}"
            f"@{self.host}:{self.port}/{database}"
        )

    def run(self, coro) -> object:
        """Drive ``coro`` to completion on the persistent loop."""
        return self.loop.run_until_complete(coro)


@pytest.fixture(scope="module")
def db_env() -> Iterator[_DbEnv]:
    """Start PostgreSQL once and yield connection params on a persistent loop."""
    if not _docker_available():
        pytest.skip("Docker is not available; skipping DB-backed property test")

    with PostgresContainer("postgres:16-alpine") as postgres:
        loop = asyncio.new_event_loop()
        env = _DbEnv(
            loop=loop,
            host=postgres.get_container_host_ip(),
            port=str(postgres.get_exposed_port(5432)),
            user=postgres.username,
            password=postgres.password,
            admin_db=postgres.dbname,
        )
        try:
            yield env
        finally:
            loop.close()


# ---------------------------------------------------------------------------
# Database lifecycle helpers (CREATE/DROP DATABASE over raw asyncpg)
# ---------------------------------------------------------------------------


async def _create_database(env: _DbEnv, name: str) -> None:
    """Create an empty database ``name`` over an autocommit asyncpg connection.

    ``CREATE DATABASE`` cannot run inside a transaction block, so raw asyncpg
    (which executes statements outside an implicit transaction) is used. ``name``
    is a locally generated, SQL-safe identifier — never user input.
    """
    conn = await asyncpg.connect(env.admin_dsn())
    try:
        await conn.execute(f'CREATE DATABASE "{name}"')
    finally:
        await conn.close()


async def _drop_database(env: _DbEnv, name: str) -> None:
    """Drop database ``name`` (``WITH (FORCE)`` to evict any lingering session).

    ``WITH (FORCE)`` (PostgreSQL ≥ 13; the container runs 16) terminates any
    leftover backend connections so the drop never races engine teardown.
    """
    conn = await asyncpg.connect(env.admin_dsn())
    try:
        await conn.execute(f'DROP DATABASE IF EXISTS "{name}" WITH (FORCE)')
    finally:
        await conn.close()


# ---------------------------------------------------------------------------
# Canonical structure introspection — a deterministic, comparable schema dict
# ---------------------------------------------------------------------------


async def _canonical_structure(conn: asyncpg.Connection) -> dict[str, object]:
    """Introspect the ``global_catalog`` schema into a canonical structure dict.

    Every component is reduced to plain, order-stable Python primitives so two
    independently migrated databases compare equal iff they are structurally
    identical. Only structure that is deterministic across databases is
    captured — notably CHECK constraints are *excluded* because PostgreSQL names
    implicit NOT NULL checks with per-database OIDs (nullability is already
    captured per column), which would otherwise differ between targets.
    """
    # 1) Base tables (set, rendered sorted).
    table_rows = await conn.fetch(
        """
        SELECT table_name
        FROM information_schema.tables
        WHERE table_schema = $1 AND table_type = 'BASE TABLE'
        """,
        _SCHEMA,
    )
    tables = sorted(r["table_name"] for r in table_rows)

    # 2) Columns: name, type, nullability, default, length — per (table, column).
    column_rows = await conn.fetch(
        """
        SELECT table_name, column_name, data_type, udt_name,
               is_nullable, column_default, character_maximum_length
        FROM information_schema.columns
        WHERE table_schema = $1
        ORDER BY table_name, column_name
        """,
        _SCHEMA,
    )
    columns = [
        (
            r["table_name"],
            r["column_name"],
            r["data_type"],
            r["udt_name"],
            r["is_nullable"],
            r["column_default"],
            r["character_maximum_length"],
        )
        for r in column_rows
    ]

    # 3) Enum labels for tenant_tier and user_role (in defined sort order).
    enum_rows = await conn.fetch(
        """
        SELECT t.typname, e.enumlabel
        FROM pg_type t
        JOIN pg_enum e ON e.enumtypid = t.oid
        JOIN pg_namespace n ON n.oid = t.typnamespace
        WHERE n.nspname = $1
        ORDER BY t.typname, e.enumsortorder
        """,
        _SCHEMA,
    )
    enums: dict[str, list[str]] = {}
    for r in enum_rows:
        enums.setdefault(r["typname"], []).append(r["enumlabel"])

    # 4) Constraints: PK / UNIQUE / FK with their ordered key columns. Keyed by
    #    (table, type, name) so a stable, comparable list can be built.
    constraint_rows = await conn.fetch(
        """
        SELECT tc.table_name, tc.constraint_type, tc.constraint_name,
               kcu.column_name, kcu.ordinal_position
        FROM information_schema.table_constraints tc
        JOIN information_schema.key_column_usage kcu
          ON tc.constraint_name = kcu.constraint_name
         AND tc.constraint_schema = kcu.constraint_schema
        WHERE tc.table_schema = $1
          AND tc.constraint_type IN ('PRIMARY KEY', 'UNIQUE', 'FOREIGN KEY')
        ORDER BY tc.table_name, tc.constraint_type, tc.constraint_name,
                 kcu.ordinal_position
        """,
        _SCHEMA,
    )
    grouped: dict[tuple[str, str, str], list[str]] = {}
    for r in constraint_rows:
        key = (r["table_name"], r["constraint_type"], r["constraint_name"])
        grouped.setdefault(key, []).append(r["column_name"])
    constraints = sorted(
        (table, ctype, name, tuple(cols))
        for (table, ctype, name), cols in grouped.items()
    )

    # 5) Indexes: name + full definition (schema-qualified, so deterministic).
    index_rows = await conn.fetch(
        """
        SELECT indexname, indexdef
        FROM pg_indexes
        WHERE schemaname = $1
        ORDER BY indexname
        """,
        _SCHEMA,
    )
    indexes = [(r["indexname"], r["indexdef"]) for r in index_rows]

    return {
        "tables": tables,
        "columns": columns,
        "enums": {name: labels for name, labels in sorted(enums.items())},
        "constraints": constraints,
        "indexes": indexes,
    }


async def _apply_and_introspect(env: _DbEnv, database: str) -> dict[str, object]:
    """Apply the catalog set to ``database`` and return its canonical structure.

    The async engine is disposed *before* introspection (and well before the DB
    is dropped) so no pooled connection lingers against the target database.
    """
    engine = create_async_engine(env.async_url(database))
    try:
        await upgrade_global_catalog(engine)
    finally:
        await engine.dispose()

    conn = await asyncpg.connect(env.raw_dsn(database))
    try:
        return await _canonical_structure(conn)
    finally:
        await conn.close()


# ---------------------------------------------------------------------------
# Hypothesis generator: a SQL-safe suffix used to build two distinct DB names
# ---------------------------------------------------------------------------

# Suffix from the identifier grammar; the final names are ``cat_<suffix>_<uuid>_a``
# / ``..._b`` so they (a) match ^[a-z_][a-z0-9_]{0,62}$, (b) stay well under the
# 63-byte limit, and (c) are globally unique per example (the uuid component),
# avoiding "database already exists" across repeated/duplicate suffixes.
_name_suffix = st.from_regex(r"[a-z0-9_]{0,20}", fullmatch=True)

_HEALTH = [HealthCheck.function_scoped_fixture]


# ---------------------------------------------------------------------------
# Property: the catalog migration is deterministic across independent targets
# ---------------------------------------------------------------------------


@settings(max_examples=100, deadline=None, suppress_health_check=_HEALTH)
@given(suffix=_name_suffix)
def test_catalog_migration_is_deterministic_across_targets(
    db_env: _DbEnv, suffix: str
) -> None:
    """Two independent empty DBs migrate to structurally identical schemas (Req 9.3)."""
    token = f"{suffix}_{uuid.uuid4().hex[:8]}"
    name_a = f"cat_{token}_a"
    name_b = f"cat_{token}_b"

    async def _check() -> None:
        await _create_database(db_env, name_a)
        await _create_database(db_env, name_b)
        try:
            struct_a = await _apply_and_introspect(db_env, name_a)
            struct_b = await _apply_and_introspect(db_env, name_b)

            # Structural identity across the two independent targets. Compare
            # component-by-component so any divergence names the offending part.
            for component in ("tables", "columns", "enums", "constraints", "indexes"):
                assert struct_a[component] == struct_b[component], (
                    f"{component!r} differ between independent catalog targets:\n"
                    f"  {name_a}: {struct_a[component]!r}\n"
                    f"  {name_b}: {struct_b[component]!r}"
                )
        finally:
            # Drop both DBs regardless of outcome so state never accumulates.
            await _drop_database(db_env, name_a)
            await _drop_database(db_env, name_b)

    db_env.run(_check())
