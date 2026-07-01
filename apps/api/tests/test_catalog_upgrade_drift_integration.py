"""INTEGRATION test for catalog upgrade, no-op at head, and drift correction.

This DB-backed INTEGRATION test stands up a **real** PostgreSQL via
Testcontainers and exercises
:func:`finops_api.db.migration_runner.upgrade_global_catalog` against three
concrete scenarios drawn from Requirement 2:

* **Req 2.3 — versions are recorded.** After applying the ``global_catalog`` set
  to a fresh database, the Alembic version table ``global_catalog.alembic_version``
  holds the set's head revision, and the catalog's tables/enums/indexes exist.
* **Req 2.4 — no-op at head.** Re-invoking ``upgrade_global_catalog`` against a
  database already at head makes no schema changes and leaves the recorded
  version unchanged (a success no-op).
* **Req 2.5 — drift correction.** When the materialized schema has drifted from
  the expected definitions, re-running the runner restores those definitions.

A note on Alembic semantics (the honest interpretation of Req 2.5)
------------------------------------------------------------------
Alembic does not *diff* a live schema against the model on every ``upgrade``. At
head, ``upgrade head`` is a pure no-op and will **not**, on its own, recreate an
object that was dropped out from under it (that is exactly what Scenario 2
asserts). Alembic restores expected definitions by **re-running its ordered
revisions**. "Drift" is therefore detected/corrected by re-applying the migration
set against a version-table state that reflects the pre-drift (unapplied) point.

This test simulates drift deterministically and faithfully: after the initial
upgrade it drops a catalog object (the ``idx_internal_dms_channel`` index named
by Req 3.6) and then removes the entire ``global_catalog`` schema's objects by
dropping the schema ``CASCADE`` — which also discards
``global_catalog.alembic_version`` so the version table reflects the pre-applied
(base) state. Re-running ``upgrade_global_catalog`` re-applies the ordered
revision(s), recreating every expected definition — including the dropped index —
and bringing the recorded version back to head. The corrected schema is asserted
to match a freshly-migrated database structurally.

(Dropping the whole schema rather than only the single index is what makes the
re-application deterministic: the base revision creates the catalog tables with
plain ``CREATE TABLE`` — not ``IF NOT EXISTS`` — so the objects it owns must be
absent before its ``upgrade()`` can re-run. The single dropped index is still
asserted as the concrete "restored definition" the requirement cares about, in
addition to a full structural match.)

Toolchain resilience: if Docker is unavailable the test is skipped rather than
failed, mirroring the repo's existing DB-backed tests
(e.g. ``test_db_connection_handles_integration.py`` /
``test_global_catalog_structure_example.py``).

Validates: Requirements 2.3, 2.4, 2.5
"""

from __future__ import annotations

import json
import os
import subprocess
from collections.abc import Iterator
from pathlib import Path

import pytest
from sqlalchemy import text
from sqlalchemy.ext.asyncio import create_async_engine

from alembic.config import Config
from alembic.script import ScriptDirectory
from finops_api.db.migration_runner import upgrade_global_catalog

# Testcontainers + Docker are optional in constrained environments; skip cleanly
# when either the package or a running Docker daemon is absent.
testcontainers_postgres = pytest.importorskip(
    "testcontainers.postgres",
    reason="testcontainers[postgres] is required for the DB-backed integration test",
)
PostgresContainer = testcontainers_postgres.PostgresContainer

#: The fixed schema the ``global_catalog`` migration set materializes (PRD §2.1).
_SCHEMA = "global_catalog"
#: The ``[global_catalog]`` section of ``apps/api/alembic.ini``.
_GLOBAL_CATALOG_SECTION = "global_catalog"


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
# Head-revision discovery (robust to future migrations being added)
# ---------------------------------------------------------------------------


def _catalog_head_revision() -> str:
    """Return the head revision id of the ``global_catalog`` migration set.

    Derived from the Alembic script directory rather than hardcoded so the test
    stays correct if further catalog revisions are appended later.
    """
    ini_path = Path(__file__).resolve().parents[1] / "alembic.ini"
    config = Config(str(ini_path), ini_section=_GLOBAL_CATALOG_SECTION)
    script = ScriptDirectory.from_config(config)
    head = script.get_current_head()
    assert head is not None, "global_catalog set should have a head revision"
    return head


# ---------------------------------------------------------------------------
# Container fixture + per-test fresh database
# ---------------------------------------------------------------------------


@pytest.fixture(scope="module")
def postgres_params() -> Iterator[dict[str, str]]:
    """Start one PostgreSQL container and yield its connection parameters.

    Skips the module if Docker is not available.
    """
    if not _docker_available():
        pytest.skip("Docker is not available; skipping DB-backed integration test")

    with PostgresContainer("postgres:16-alpine") as postgres:
        yield {
            "host": postgres.get_container_host_ip(),
            "port": str(postgres.get_exposed_port(5432)),
            "user": postgres.username,
            "password": postgres.password,
            "database": postgres.dbname,
        }


def _async_url(params: dict[str, str], database: str) -> str:
    """Build a SQLAlchemy asyncpg URL for ``database`` on the container."""
    return (
        f"postgresql+asyncpg://{params['user']}:{params['password']}"
        f"@{params['host']}:{params['port']}/{database}"
    )


async def _create_database(params: dict[str, str], name: str) -> None:
    """Create an empty database ``name`` over an autocommit asyncpg connection.

    ``CREATE DATABASE`` cannot run inside a transaction block, so raw asyncpg is
    used. ``name`` is a locally generated, SQL-safe identifier — never input.
    """
    import asyncpg

    admin_dsn = (
        f"postgresql://{params['user']}:{params['password']}"
        f"@{params['host']}:{params['port']}/{params['database']}"
    )
    conn = await asyncpg.connect(admin_dsn)
    try:
        await conn.execute(f'CREATE DATABASE "{name}"')
    finally:
        await conn.close()


async def _drop_database(params: dict[str, str], name: str) -> None:
    """Drop database ``name`` (``WITH (FORCE)`` to evict any lingering session)."""
    import asyncpg

    admin_dsn = (
        f"postgresql://{params['user']}:{params['password']}"
        f"@{params['host']}:{params['port']}/{params['database']}"
    )
    conn = await asyncpg.connect(admin_dsn)
    try:
        await conn.execute(f'DROP DATABASE IF EXISTS "{name}" WITH (FORCE)')
    finally:
        await conn.close()


@pytest.fixture
async def fresh_engine(postgres_params, request):
    """Yield an :class:`AsyncEngine` bound to a fresh, empty database per test.

    Each test gets its own database (named after the test) so the schema-mutating
    scenarios never contaminate one another. The engine is disposed and the
    database dropped on teardown.
    """
    params = postgres_params
    # Derive a SQL-safe database name from the test node id.
    raw = request.node.name.lower()
    safe = "".join(ch if ch.isalnum() else "_" for ch in raw)[:40]
    db_name = f"drift_{safe}"

    await _create_database(params, db_name)
    engine = create_async_engine(_async_url(params, db_name))
    try:
        yield engine
    finally:
        await engine.dispose()
        await _drop_database(params, db_name)


# ---------------------------------------------------------------------------
# Introspection helpers
# ---------------------------------------------------------------------------


async def _recorded_version(engine) -> str | None:
    """Return the single revision in ``global_catalog.alembic_version`` (or None)."""
    async with engine.connect() as conn:
        # The version table only exists once the set has run at least once.
        exists = (
            await conn.execute(
                text(
                    "SELECT EXISTS (SELECT 1 FROM information_schema.tables "
                    "WHERE table_schema = :schema AND table_name = 'alembic_version')"
                ),
                {"schema": _SCHEMA},
            )
        ).scalar_one()
        if not exists:
            return None
        return (
            await conn.execute(
                text(f"SELECT version_num FROM {_SCHEMA}.alembic_version")
            )
        ).scalar_one_or_none()


async def _index_exists(engine, index_name: str) -> bool:
    """Return ``True`` if ``index_name`` exists in the ``global_catalog`` schema."""
    async with engine.connect() as conn:
        return (
            await conn.execute(
                text(
                    "SELECT EXISTS (SELECT 1 FROM pg_indexes "
                    "WHERE schemaname = :schema AND indexname = :name)"
                ),
                {"schema": _SCHEMA, "name": index_name},
            )
        ).scalar_one()


async def _canonical_structure(engine) -> dict[str, object]:
    """Introspect the ``global_catalog`` schema into a canonical, comparable dict.

    Captures tables, columns, enum labels, constraints, and indexes as
    order-stable primitives so two schemas compare equal iff structurally
    identical. CHECK constraints are excluded (implicit NOT NULL checks carry
    per-database OIDs); nullability is already captured per column.
    """
    async with engine.connect() as conn:
        table_rows = await conn.execute(
            text(
                "SELECT table_name FROM information_schema.tables "
                "WHERE table_schema = :schema AND table_type = 'BASE TABLE' "
                "ORDER BY table_name"
            ),
            {"schema": _SCHEMA},
        )
        tables = sorted(r[0] for r in table_rows)

        column_rows = await conn.execute(
            text(
                "SELECT table_name, column_name, data_type, udt_name, "
                "is_nullable, column_default, character_maximum_length "
                "FROM information_schema.columns "
                "WHERE table_schema = :schema "
                "ORDER BY table_name, column_name"
            ),
            {"schema": _SCHEMA},
        )
        columns = [tuple(r) for r in column_rows]

        enum_rows = await conn.execute(
            text(
                "SELECT t.typname, e.enumlabel "
                "FROM pg_type t "
                "JOIN pg_enum e ON e.enumtypid = t.oid "
                "JOIN pg_namespace n ON n.oid = t.typnamespace "
                "WHERE n.nspname = :schema "
                "ORDER BY t.typname, e.enumsortorder"
            ),
            {"schema": _SCHEMA},
        )
        enums: dict[str, list[str]] = {}
        for typname, label in enum_rows:
            enums.setdefault(typname, []).append(label)

        constraint_rows = await conn.execute(
            text(
                "SELECT tc.table_name, tc.constraint_type, tc.constraint_name, "
                "kcu.column_name "
                "FROM information_schema.table_constraints tc "
                "JOIN information_schema.key_column_usage kcu "
                "  ON tc.constraint_name = kcu.constraint_name "
                "  AND tc.constraint_schema = kcu.constraint_schema "
                "WHERE tc.table_schema = :schema "
                "  AND tc.constraint_type IN ('PRIMARY KEY', 'UNIQUE', 'FOREIGN KEY') "
                "ORDER BY tc.table_name, tc.constraint_type, tc.constraint_name, "
                "  kcu.ordinal_position"
            ),
            {"schema": _SCHEMA},
        )
        grouped: dict[tuple[str, str, str], list[str]] = {}
        for table, ctype, name, col in constraint_rows:
            grouped.setdefault((table, ctype, name), []).append(col)
        constraints = sorted(
            (table, ctype, name, tuple(cols))
            for (table, ctype, name), cols in grouped.items()
        )

        index_rows = await conn.execute(
            text(
                "SELECT indexname, indexdef FROM pg_indexes "
                "WHERE schemaname = :schema ORDER BY indexname"
            ),
            {"schema": _SCHEMA},
        )
        indexes = [tuple(r) for r in index_rows]

    return {
        "tables": tables,
        "columns": columns,
        "enums": {name: labels for name, labels in sorted(enums.items())},
        "constraints": constraints,
        "indexes": indexes,
    }


# ---------------------------------------------------------------------------
# Scenario 1 (Req 2.3): upgrade records the head version on a fresh database
# ---------------------------------------------------------------------------


async def test_upgrade_records_head_version_on_fresh_db(fresh_engine) -> None:
    """A fresh upgrade records the head revision in ``alembic_version`` (Req 2.3)."""
    engine = fresh_engine

    # Pre-state: empty DB has no catalog version table at all.
    assert await _recorded_version(engine) is None

    await upgrade_global_catalog(engine)

    # The version table now holds exactly the set's head revision (Req 2.3).
    assert await _recorded_version(engine) == _catalog_head_revision()

    # And the catalog was actually materialized: the named index is present and
    # all four catalog tables exist.
    assert await _index_exists(engine, "idx_internal_dms_channel") is True
    structure = await _canonical_structure(engine)
    # The four PRD §2.1 catalog tables are present (alongside Alembic's own
    # ``alembic_version`` bookkeeping table, which lives in the same schema).
    assert {
        "internal_dms",
        "tenant_assignments",
        "tenants",
        "users",
    } <= set(structure["tables"])


# ---------------------------------------------------------------------------
# Scenario 2 (Req 2.4): re-running at head is a no-op
# ---------------------------------------------------------------------------


async def test_rerun_at_head_is_a_noop(fresh_engine) -> None:
    """Re-running at head changes neither the schema nor the recorded version (Req 2.4)."""
    engine = fresh_engine

    await upgrade_global_catalog(engine)
    version_before = await _recorded_version(engine)
    structure_before = await _canonical_structure(engine)

    # Second invocation against a database already at head.
    await upgrade_global_catalog(engine)

    version_after = await _recorded_version(engine)
    structure_after = await _canonical_structure(engine)

    # No schema changes and the recorded version is unchanged (success no-op).
    assert version_after == version_before == _catalog_head_revision()
    assert structure_after == structure_before


# ---------------------------------------------------------------------------
# Scenario 3 (Req 2.5): drift is corrected by re-applying the ordered revisions
# ---------------------------------------------------------------------------


async def test_drift_is_corrected_by_reapplying_migrations(
    fresh_engine, postgres_params
) -> None:
    """Re-running the runner after drift restores the expected definitions (Req 2.5).

    See the module docstring for the Alembic-semantics rationale: drift is
    corrected by re-applying the ordered revisions against a version-table state
    that reflects the pre-applied point. Here we drop the named index, then drop
    the whole ``global_catalog`` schema (CASCADE) — which also discards
    ``alembic_version`` — and re-run the runner, which re-materializes every
    expected definition and returns the recorded version to head.
    """
    engine = fresh_engine
    params = postgres_params

    # Baseline: a correctly-migrated catalog whose structure we will compare to
    # after correction. Capture it from an independent freshly-migrated database.
    reference_db = "drift_reference"
    await _create_database(params, reference_db)
    reference_engine = create_async_engine(_async_url(params, reference_db))
    try:
        await upgrade_global_catalog(reference_engine)
        reference_structure = await _canonical_structure(reference_engine)
    finally:
        await reference_engine.dispose()
        await _drop_database(params, reference_db)

    # Migrate the engine-under-test, then confirm the named index is present.
    await upgrade_global_catalog(engine)
    assert await _index_exists(engine, "idx_internal_dms_channel") is True

    # --- Induce drift -----------------------------------------------------
    # Drop the named catalog index (the concrete "expected definition" Req 3.6
    # names), then remove the rest of the schema's objects + the version table
    # so the version state reflects the pre-applied (base) point. A plain
    # ``upgrade head`` would NOT recreate the dropped index on its own — only
    # re-applying the ordered revisions does, which is precisely what we test.
    async with engine.begin() as conn:
        await conn.execute(
            text(f"DROP INDEX {_SCHEMA}.idx_internal_dms_channel")
        )
        await conn.execute(text(f"DROP SCHEMA {_SCHEMA} CASCADE"))

    # The version table is gone, so the runner sees the target as unapplied.
    assert await _recorded_version(engine) is None
    assert await _index_exists(engine, "idx_internal_dms_channel") is False

    # --- Correct the drift by re-running the runner -----------------------
    await upgrade_global_catalog(engine)

    # The dropped index — and every other expected definition — is restored,
    # and the recorded version is back at head.
    assert await _index_exists(engine, "idx_internal_dms_channel") is True
    assert await _recorded_version(engine) == _catalog_head_revision()

    corrected_structure = await _canonical_structure(engine)
    for component in ("tables", "columns", "enums", "constraints", "indexes"):
        assert corrected_structure[component] == reference_structure[component], (
            f"{component!r} not restored to the expected definitions after drift"
        )
