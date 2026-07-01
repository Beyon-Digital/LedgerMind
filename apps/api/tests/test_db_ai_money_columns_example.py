"""EXAMPLE structural assertions for the ``AI_Table_Set`` money columns.

# Feature: ai-copilot-dspy — EXAMPLE (Task 4.2)

This spec authors **no migration of its own** (Req 13.1, 13.4): the AI tables are
attached to spec-1's ``tenant_metadata`` and their physical creation is owned by
the spec-1 ``Tenant_Schema_Template``.  This EXAMPLE test verifies two facts:

1. **Money columns are exact ``NUMERIC(28, 4)`` in the catalog (Req 13.3).**
   After applying the spec-1 migration sets into a fresh test schema and then
   materializing the AI tables through the *shared* ``tenant_metadata`` (the same
   ``MetaData`` the spec-1 template owns), the PostgreSQL catalog reports each AI
   monetary column — ``ai_suggestions.proposed_amount`` and
   ``ai_reconciliation_proposals.proposed_amount`` — as ``numeric_precision = 28``
   and ``numeric_scale = 4``.

2. **This package contributes no migration of its own (Req 13.1, 13.4).** The
   ``finops_api.copilot`` package ships no Alembic/migration module and no
   migration directory layout.

Mechanism detail mirrored from the task: ``upgrade_tenant_template`` runs the
*fixed* spec-1 Alembic revisions, which predate the AI tables and therefore do
**not** create them.  So the fixture applies the catalog + template sets first,
then creates the AI tables from the shared ``tenant_metadata`` bound to the test
schema via ``schema_translate_map={None: schema}`` (importing
``finops_api.copilot.tables`` registers them on that shared ``MetaData``).  This
exactly models how the spec-1 template — which owns ``tenant_metadata`` — will
materialize them inside each tenant schema, without this package owning any DDL.

Toolchain resilience: if Docker is unavailable the DB-backed assertion is skipped
rather than failed, mirroring the repo's existing DB-backed tests
(e.g. ``test_db_money_decimal_roundtrip_property.py``).  The no-migration
assertion is pure and always runs.

_Validates: Requirements 13.1, 13.3, 13.4_
"""

from __future__ import annotations

import asyncio
import importlib
import json
import os
import pkgutil
import subprocess
from collections.abc import Iterator
from pathlib import Path

import pytest
from sqlalchemy import text
from sqlalchemy.ext.asyncio import AsyncEngine, create_async_engine

from finops_api.db.migration_runner import (
    upgrade_global_catalog,
    upgrade_tenant_template,
)
from finops_api.db.tables import tenant_metadata

# Importing the copilot tables registers the AI_Table_Set on the shared
# spec-1 ``tenant_metadata`` (the template's MetaData), so ``create_all`` below
# materializes them inside the test schema — exactly as the template will.
from finops_api.copilot.tables import (
    AI_TABLE_SET,
    ai_reconciliation_proposals,
    ai_suggestions,
)

# Testcontainers + Docker are optional in constrained environments; skip cleanly
# when either the package or a running Docker daemon is absent.
testcontainers_postgres = pytest.importorskip(
    "testcontainers.postgres",
    reason="testcontainers[postgres] is required for the DB-backed example test",
)
PostgresContainer = testcontainers_postgres.PostgresContainer

#: The per-tenant template schema the AI tables are materialized into.
_TEMPLATE_SCHEMA = "tenant_test"

#: The AI monetary columns this EXAMPLE asserts as exact NUMERIC(28, 4) (Req 13.3).
#: ``match_confidence`` is deliberately excluded — it is an advisory score
#: (NUMERIC(5, 4)), not money.
_MONEY_COLUMNS = (
    (ai_suggestions.name, "proposed_amount"),
    (ai_reconciliation_proposals.name, "proposed_amount"),
)

#: The exact-decimal money contract: NUMERIC(28, 4).
_EXPECTED_PRECISION = 28
_EXPECTED_SCALE = 4

# Substrings that would indicate this package owns a migration / Alembic module.
_MIGRATION_TOKENS = ("alembic", "migration", "versions")


# ---------------------------------------------------------------------------
# Docker discovery helpers (mirrors test_db_money_decimal_roundtrip_property.py)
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
# Module fixture: one container, both migration sets, AI tables materialized
# ---------------------------------------------------------------------------


class _DbEnv:
    """A reusable event loop + SQLAlchemy async engine bound to the migrated DB."""

    def __init__(self, loop: asyncio.AbstractEventLoop, engine: AsyncEngine) -> None:
        self.loop = loop
        self.engine = engine

    def run(self, coro) -> object:
        """Drive ``coro`` to completion on the persistent loop."""
        return self.loop.run_until_complete(coro)


@pytest.fixture(scope="module")
def db_env() -> Iterator[_DbEnv]:
    """Start PostgreSQL once, apply both spec-1 sets, materialize the AI tables.

    The catalog set is applied first (for the ``uuid-ossp`` extension), then the
    fixed ``tenant_template`` Alembic revisions are applied into
    ``_TEMPLATE_SCHEMA``.  Those fixed revisions predate the AI tables and do not
    create them, so the AI tables are then created from the shared
    ``tenant_metadata`` (restricted to ``AI_TABLE_SET``) with the engine's
    ``schema_translate_map`` routing the unqualified names into the test schema —
    modelling the spec-1 template that owns that ``MetaData``.
    """
    if not _docker_available():
        pytest.skip("Docker is not available; skipping DB-backed example test")

    with PostgresContainer("postgres:16-alpine") as postgres:
        host = postgres.get_container_host_ip()
        port = str(postgres.get_exposed_port(5432))
        user = postgres.username
        password = postgres.password
        database = postgres.dbname

        async_url = f"postgresql+asyncpg://{user}:{password}@{host}:{port}/{database}"

        loop = asyncio.new_event_loop()

        async def _setup() -> AsyncEngine:
            # Apply both fixed spec-1 migration sets through the production runner.
            migration_engine = create_async_engine(async_url)
            try:
                await upgrade_global_catalog(migration_engine)
                await upgrade_tenant_template(migration_engine, _TEMPLATE_SCHEMA)
            finally:
                await migration_engine.dispose()

            # An engine whose unqualified names resolve into the test schema —
            # the same routing the runtime Connection_Resolver applies.
            engine = create_async_engine(
                async_url,
                execution_options={"schema_translate_map": {None: _TEMPLATE_SCHEMA}},
            )

            # The fixed tenant_template revisions do NOT create the AI tables
            # (added after those migrations); create them from the shared
            # tenant_metadata so the template's MetaData owns the DDL. ``tables``
            # restricts creation to the AI_Table_Set; ``checkfirst`` leaves the
            # already-migrated spec-1 tables untouched.
            async with engine.begin() as connection:
                await connection.run_sync(
                    lambda sync_conn: tenant_metadata.create_all(
                        sync_conn,
                        tables=list(AI_TABLE_SET),
                        checkfirst=True,
                    )
                )
            return engine

        engine = loop.run_until_complete(_setup())
        env = _DbEnv(loop, engine)
        try:
            yield env
        finally:
            loop.run_until_complete(engine.dispose())
            loop.close()


# ---------------------------------------------------------------------------
# EXAMPLE: every AI monetary column is NUMERIC(28, 4) in the catalog (Req 13.3)
# ---------------------------------------------------------------------------


@pytest.mark.parametrize(("table_name", "column_name"), _MONEY_COLUMNS)
def test_ai_money_column_is_numeric_28_4(
    db_env: _DbEnv, table_name: str, column_name: str
) -> None:
    """Each AI monetary column is exact ``NUMERIC(28, 4)`` in the catalog (Req 13.3)."""

    async def _check() -> None:
        async with db_env.engine.connect() as conn:
            result = await conn.execute(
                text(
                    "SELECT data_type, numeric_precision, numeric_scale "
                    "FROM information_schema.columns "
                    "WHERE table_schema = :schema "
                    "AND table_name = :table "
                    "AND column_name = :column"
                ),
                {
                    "schema": _TEMPLATE_SCHEMA,
                    "table": table_name,
                    "column": column_name,
                },
            )
            row = result.first()

        assert row is not None, (
            f"{table_name}.{column_name} was not created in schema "
            f"{_TEMPLATE_SCHEMA!r}; the AI_Table_Set must be materialized via "
            "the shared tenant_metadata template"
        )
        data_type, precision, scale = row
        assert data_type == "numeric", (
            f"{table_name}.{column_name} must be exact NUMERIC (not {data_type!r}); "
            "money is never a binary float (Req 13.3)"
        )
        assert precision == _EXPECTED_PRECISION, (
            f"{table_name}.{column_name} precision must be {_EXPECTED_PRECISION}, "
            f"got {precision}"
        )
        assert scale == _EXPECTED_SCALE, (
            f"{table_name}.{column_name} scale must be {_EXPECTED_SCALE}, got {scale}"
        )

    db_env.run(_check())


# ---------------------------------------------------------------------------
# EXAMPLE: this package contributes no migration of its own (Req 13.1, 13.4)
# ---------------------------------------------------------------------------


def test_copilot_package_authors_no_migration() -> None:
    """The ``copilot`` package ships no Alembic/migration module (Req 13.1, 13.4)."""
    copilot = importlib.import_module("finops_api.copilot")

    # No shipped submodule name implies a migration/alembic module.
    offending_modules = {
        module_info.name.lower()
        for module_info in pkgutil.iter_modules(copilot.__path__)
        if any(token in module_info.name.lower() for token in _MIGRATION_TOKENS)
    }
    assert not offending_modules, (
        "copilot package must author no migration/alembic module; "
        f"found {sorted(offending_modules)} — AI-table creation is owned by the "
        "spec-1 Tenant_Schema_Template (Req 13.1, 13.4)"
    )

    # The package directory carries no migration layout (e.g. a versions/ dir).
    package_dir = Path(copilot.__path__[0])
    offending_layout = {
        child.name
        for child in package_dir.iterdir()
        if any(token in child.name.lower() for token in _MIGRATION_TOKENS)
    }
    assert not offending_layout, (
        "copilot package directory must carry no migration layout; "
        f"found {sorted(offending_layout)} (Req 13.1, 13.4)"
    )
