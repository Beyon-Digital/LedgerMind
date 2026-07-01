"""DB-backed property test for migration and template-application idempotency.

# Feature: data-persistence-foundation, Property 9: Migration and template application are idempotent

**Property:** for any target that is *already at head* — the ``global_catalog``
catalog database, a provisioned ``tenant_template`` schema, or (structurally) a
silo database — re-applying the migration set makes **no schema changes**, exits
with a success status (no exception), and leaves every table, column, enum,
constraint, index, **and trigger** identical to its post-first-application state.

This stands up a **real** PostgreSQL via Testcontainers (one container for the
whole module). The ``global_catalog`` set is applied once up front, so the
catalog database is held at head for the duration. For each Hypothesis example
(≥100 iterations) the test exercises two already-at-head targets:

* **Catalog (already migrated):** capture the canonical structure of the
  ``global_catalog`` schema, re-run :func:`upgrade_global_catalog`, then capture
  again — the two structures must be identical and the re-apply must not raise
  (Req 9.1).
* **Provisioned tenant schema:** apply :func:`upgrade_tenant_template` into a
  freshly generated ``t_<suffix>`` schema to reach head, capture its canonical
  structure (including the ``events_append_only`` trigger), apply the template
  **again** at head, then capture once more — the two structures must be
  identical and the re-apply must not raise (Req 6.4, 9.2, 9.4). A provisioned
  pool schema and a silo database differ only in *where* the template lands
  (a named schema vs. a database's ``public`` schema); applying into an arbitrary
  named schema therefore exercises the same idempotent template-at-head path.

The canonical structure is introspected from ``information_schema``/``pg_catalog``
into order-stable Python primitives, **extended to include triggers** (via
``pg_trigger`` joined to ``pg_class``/``pg_namespace``, excluding internal
constraint triggers ``tgisinternal``) so the append-only trigger's idempotency is
covered. "No schema changes" is asserted by comparing the canonical-structure
dicts captured immediately before and after the second (at-head) apply.

Generated schemas are idempotent DDL and are simply left in place across examples
(a repeated name re-applies as a success no-op and still satisfies every
assertion), mirroring the established arbitrary-schema property test.

Toolchain resilience: if Docker is unavailable the test is skipped rather than
failed, mirroring the repo's existing DB-backed tests.

**Validates: Requirements 6.4, 9.1, 9.2, 9.4**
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

#: The fixed schema the ``global_catalog`` migration set materializes (PRD §2.1).
_CATALOG_SCHEMA = "global_catalog"


# ---------------------------------------------------------------------------
# Docker discovery helpers (mirrors test_db_catalog_deterministic_property.py)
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
# Module fixture: one container, catalog applied once, one reusable connection
# ---------------------------------------------------------------------------


class _DbEnv:
    """A reusable event loop + async engine + asyncpg connection bound to the DB."""

    def __init__(
        self,
        loop: asyncio.AbstractEventLoop,
        engine,
        conn: asyncpg.Connection,
    ) -> None:
        self.loop = loop
        self.engine = engine
        self.conn = conn

    def run(self, coro) -> object:
        """Drive ``coro`` to completion on the persistent loop."""
        return self.loop.run_until_complete(coro)


@pytest.fixture(scope="module")
def db_env() -> Iterator[_DbEnv]:
    """Start PostgreSQL once, apply the catalog set, yield a live connection.

    A single dedicated event loop owns the catalog migration, the async engine
    reused by every example's re-apply calls, and the asyncpg connection used for
    introspection. Keeping one loop for the whole module avoids the
    cross-event-loop pitfalls of ``asyncio.run`` per example (asyncpg connections
    and async engine pools are bound to the loop that created them).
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

        async def _setup() -> asyncpg.Connection:
            # Apply the catalog set once so the catalog DB is held at head for the
            # whole module; per-example re-applies must then be success no-ops.
            await upgrade_global_catalog(engine)
            return await asyncpg.connect(raw_dsn)

        conn = loop.run_until_complete(_setup())
        env = _DbEnv(loop, engine, conn)
        try:
            yield env
        finally:
            loop.run_until_complete(conn.close())
            loop.run_until_complete(engine.dispose())
            loop.close()


# ---------------------------------------------------------------------------
# Canonical structure introspection — a deterministic, comparable schema dict
# (extended from the catalog/template property tests to ALSO capture triggers)
# ---------------------------------------------------------------------------


async def _canonical_structure(
    conn: asyncpg.Connection, schema: str
) -> dict[str, object]:
    """Introspect ``schema`` into a canonical, order-stable structure dict.

    Every component is reduced to plain, order-stable Python primitives so a
    schema compares equal to itself iff nothing structural changed across a
    re-apply. Captured components: tables, columns, enums, constraints
    (PK/UNIQUE/FK), indexes, **and triggers**. CHECK constraints are excluded
    because PostgreSQL names implicit NOT NULL checks with per-database OIDs
    (nullability is already captured per column); this matches the established
    catalog/template property tests. Triggers are included so the
    ``events_append_only`` trigger's idempotency is covered.
    """
    # 1) Base tables (set, rendered sorted).
    table_rows = await conn.fetch(
        """
        SELECT table_name
        FROM information_schema.tables
        WHERE table_schema = $1 AND table_type = 'BASE TABLE'
        """,
        schema,
    )
    tables = sorted(r["table_name"] for r in table_rows)

    # 2) Columns: name, type, nullability, default, length — per (table, column).
    column_rows = await conn.fetch(
        """
        SELECT table_name, column_name, data_type, udt_name,
               is_nullable, column_default, character_maximum_length,
               numeric_precision, numeric_scale
        FROM information_schema.columns
        WHERE table_schema = $1
        ORDER BY table_name, column_name
        """,
        schema,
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
            r["numeric_precision"],
            r["numeric_scale"],
        )
        for r in column_rows
    ]

    # 3) Enum labels for any enum types living in this schema (defined order).
    enum_rows = await conn.fetch(
        """
        SELECT t.typname, e.enumlabel
        FROM pg_type t
        JOIN pg_enum e ON e.enumtypid = t.oid
        JOIN pg_namespace n ON n.oid = t.typnamespace
        WHERE n.nspname = $1
        ORDER BY t.typname, e.enumsortorder
        """,
        schema,
    )
    enums: dict[str, list[str]] = {}
    for r in enum_rows:
        enums.setdefault(r["typname"], []).append(r["enumlabel"])

    # 4) Constraints: PK / UNIQUE / FK with their ordered key columns.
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
        schema,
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
        schema,
    )
    indexes = [(r["indexname"], r["indexdef"]) for r in index_rows]

    # 6) Triggers: per-table user triggers + their full definition. Internal
    #    constraint triggers (tgisinternal) are excluded so only declared
    #    triggers — notably ``events_append_only`` — are compared.
    trigger_rows = await conn.fetch(
        """
        SELECT c.relname AS table_name,
               t.tgname AS trigger_name,
               pg_get_triggerdef(t.oid) AS trigger_def
        FROM pg_trigger t
        JOIN pg_class c ON c.oid = t.tgrelid
        JOIN pg_namespace n ON n.oid = c.relnamespace
        WHERE n.nspname = $1 AND NOT t.tgisinternal
        ORDER BY c.relname, t.tgname
        """,
        schema,
    )
    triggers = [
        (r["table_name"], r["trigger_name"], r["trigger_def"]) for r in trigger_rows
    ]

    return {
        "tables": tables,
        "columns": columns,
        "enums": {name: labels for name, labels in sorted(enums.items())},
        "constraints": constraints,
        "indexes": indexes,
        "triggers": triggers,
    }


def _assert_identical(
    before: dict[str, object], after: dict[str, object], context: str
) -> None:
    """Assert two canonical structures are component-by-component identical."""
    for component in (
        "tables",
        "columns",
        "enums",
        "constraints",
        "indexes",
        "triggers",
    ):
        assert before[component] == after[component], (
            f"{context}: {component!r} changed across an at-head re-apply:\n"
            f"  before: {before[component]!r}\n"
            f"  after:  {after[component]!r}"
        )


# ---------------------------------------------------------------------------
# Hypothesis generator: SQL-safe schema names, always prefixed to stay safe
# ---------------------------------------------------------------------------

# A suffix from the identifier grammar; prefixed with ``t_`` at use so the final
# name (a) matches ^[a-z_][a-z0-9_]{0,62}$, (b) is well under 63 bytes, and
# (c) can never be a reserved/system schema (public / pg_* / information_schema).
_schema_suffix = st.from_regex(r"[a-z0-9_]{0,40}", fullmatch=True)

_HEALTH = [HealthCheck.function_scoped_fixture]


# ---------------------------------------------------------------------------
# Property: re-applying at head changes nothing (catalog + provisioned schema)
# ---------------------------------------------------------------------------


@settings(max_examples=100, deadline=None, suppress_health_check=_HEALTH)
@given(suffix=_schema_suffix)
def test_migration_and_template_application_are_idempotent(
    db_env: _DbEnv, suffix: str
) -> None:
    """At-head re-applies make no schema changes (Req 6.4, 9.1, 9.2, 9.4)."""
    schema = f"t_{suffix}"

    async def _check() -> None:
        conn = db_env.conn

        # --- Catalog: already at head (applied once in the module fixture). ---
        # Capture, re-apply (must succeed and be a no-op), capture again.
        catalog_before = await _canonical_structure(conn, _CATALOG_SCHEMA)
        await upgrade_global_catalog(db_env.engine)  # no exception => success
        catalog_after = await _canonical_structure(conn, _CATALOG_SCHEMA)
        _assert_identical(catalog_before, catalog_after, "global_catalog re-apply")

        # --- Provisioned tenant schema: drive it to head, then re-apply. ---
        # First application reaches head (creates schema + tables + trigger).
        await upgrade_tenant_template(db_env.engine, schema)
        template_before = await _canonical_structure(conn, schema)

        # Second application at head: must succeed and change nothing — this also
        # covers the silo path, which is the same template applied into a DB's
        # ``public`` schema (only the location differs).
        await upgrade_tenant_template(db_env.engine, schema)  # no exception
        template_after = await _canonical_structure(conn, schema)
        _assert_identical(
            template_before, template_after, f"tenant_template re-apply into {schema!r}"
        )

        # The append-only trigger must be present so its idempotency is actually
        # exercised by the trigger comparison above (guards against a vacuous pass).
        trigger_names = {name for (_t, name, _d) in template_after["triggers"]}
        assert "events_append_only" in trigger_names, (
            f"schema {schema!r} is missing the events_append_only trigger; "
            f"captured triggers: {sorted(trigger_names)}"
        )

    db_env.run(_check())
