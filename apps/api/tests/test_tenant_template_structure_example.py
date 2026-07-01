"""EXAMPLE structural assertions for the per-tenant schema template (Req 4.1, 4.3, 4.4).

This DB-backed EXAMPLE test stands up a **real** PostgreSQL via Testcontainers,
applies the ``tenant_template`` migration set into a test schema through
:func:`finops_api.db.migration_runner.upgrade_tenant_template`, and then
introspects ``information_schema`` / ``pg_catalog`` to assert the template's
*structure* matches PRD §2.2:

* **Req 4.1** — the four template tables ``events``, ``chart_of_accounts``,
  ``projected_ledger_entries``, and ``bridge_messages`` exist in the target
  schema.
* **Req 4.3** — the three ``Money_Column``s
  (``chart_of_accounts.current_balance``,
  ``projected_ledger_entries.debit_amount`` /
  ``projected_ledger_entries.credit_amount``) are ``NUMERIC(28, 4)`` — numeric
  type, precision 28, scale 4.
* **Req 4.4** — the named indexes ``idx_events_search`` and
  ``idx_ledger_accounts`` exist in the target schema.

Unlike a property test, this asserts concrete, named facts about a single
applied template — a fast, readable structural smoke over the migration's
output.

Toolchain resilience: if Docker is unavailable in the environment the test is
skipped rather than failed, mirroring the repo's existing DB-backed tests
(e.g. ``test_db_connection_handles_integration.py`` — the
``_ensure_docker_host`` helper is reused here).

Validates: Requirements 4.1, 4.3, 4.4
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

from finops_api.db.migration_runner import upgrade_tenant_template

# Testcontainers + Docker are optional in constrained environments; skip cleanly
# when either the package or a running Docker daemon is absent.
testcontainers_postgres = pytest.importorskip(
    "testcontainers.postgres",
    reason="testcontainers[postgres] is required for the DB-backed structural test",
)
PostgresContainer = testcontainers_postgres.PostgresContainer

#: The SQL-safe schema the template is applied into for this example.
_TARGET_SCHEMA = "tenant_example"

#: The four tables the template must create (Req 4.1).
_TEMPLATE_TABLES = frozenset(
    {"events", "chart_of_accounts", "projected_ledger_entries", "bridge_messages"}
)

#: The three money columns and their owning tables (Req 4.3).
_MONEY_COLUMNS = (
    ("chart_of_accounts", "current_balance"),
    ("projected_ledger_entries", "debit_amount"),
    ("projected_ledger_entries", "credit_amount"),
)

#: The named indexes the template must create (Req 4.4).
_TEMPLATE_INDEXES = frozenset({"idx_events_search", "idx_ledger_accounts"})


def _ensure_docker_host() -> None:
    """Resolve the active Docker socket into ``DOCKER_HOST`` when needed.

    Mirrors the helper in ``test_db_connection_handles_integration.py``: when
    ``DOCKER_HOST`` is unset and the default socket is missing, read the active
    context's host from ``docker context inspect`` so the Docker SDK (used by
    Testcontainers) connects to the same daemon the CLI uses. A no-op on CI
    where the default socket exists.
    """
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


@pytest.fixture(scope="module")
def template_schema_dsn() -> Iterator[str]:
    """Start PostgreSQL, apply the template into ``_TARGET_SCHEMA``, yield a DSN.

    Applies the ``tenant_template`` set once for the module via the production
    :func:`upgrade_tenant_template` entry point, then yields an ``asyncpg`` DSN
    the structural assertions introspect. Skips if Docker is unavailable.
    """
    if not _docker_available():
        pytest.skip("Docker is not available; skipping DB-backed structural test")

    with PostgresContainer("postgres:16-alpine") as postgres:
        host = postgres.get_container_host_ip()
        port = str(postgres.get_exposed_port(5432))
        user = postgres.username
        password = postgres.password
        database = postgres.dbname

        async_dsn = (
            f"postgresql+asyncpg://{user}:{password}@{host}:{port}/{database}"
        )
        yield async_dsn


@pytest.fixture
async def applied_engine(template_schema_dsn: str):
    """Yield an async engine after applying the template into ``_TARGET_SCHEMA``.

    The template is applied through the production
    :func:`upgrade_tenant_template`, which validates the schema name, creates it,
    and runs the migration set to head.
    """
    engine = create_async_engine(template_schema_dsn)
    try:
        await upgrade_tenant_template(engine, target_schema=_TARGET_SCHEMA)
        yield engine
    finally:
        await engine.dispose()


async def test_four_template_tables_exist(applied_engine) -> None:
    """All four template tables exist in the target schema (Req 4.1)."""
    async with applied_engine.connect() as conn:
        rows = await conn.execute(
            text(
                "SELECT table_name FROM information_schema.tables "
                "WHERE table_schema = :schema AND table_type = 'BASE TABLE'"
            ),
            {"schema": _TARGET_SCHEMA},
        )
        present = {name for (name,) in rows.all()}

    missing = _TEMPLATE_TABLES - present
    assert not missing, f"template tables missing from {_TARGET_SCHEMA}: {missing}"


async def test_money_columns_are_numeric_28_4(applied_engine) -> None:
    """The three money columns are ``NUMERIC(28, 4)`` (Req 4.3)."""
    async with applied_engine.connect() as conn:
        for table_name, column_name in _MONEY_COLUMNS:
            row = (
                await conn.execute(
                    text(
                        "SELECT data_type, numeric_precision, numeric_scale "
                        "FROM information_schema.columns "
                        "WHERE table_schema = :schema "
                        "AND table_name = :table AND column_name = :column"
                    ),
                    {
                        "schema": _TARGET_SCHEMA,
                        "table": table_name,
                        "column": column_name,
                    },
                )
            ).one_or_none()

            assert row is not None, (
                f"{table_name}.{column_name} not found in {_TARGET_SCHEMA}"
            )
            data_type, precision, scale = row
            assert data_type == "numeric", (
                f"{table_name}.{column_name} is {data_type}, expected numeric"
            )
            assert precision == 28, (
                f"{table_name}.{column_name} precision is {precision}, expected 28"
            )
            assert scale == 4, (
                f"{table_name}.{column_name} scale is {scale}, expected 4"
            )


async def test_template_indexes_exist(applied_engine) -> None:
    """The named template indexes exist in the target schema (Req 4.4)."""
    async with applied_engine.connect() as conn:
        rows = await conn.execute(
            text(
                "SELECT indexname FROM pg_indexes WHERE schemaname = :schema"
            ),
            {"schema": _TARGET_SCHEMA},
        )
        present = {name for (name,) in rows.all()}

    missing = _TEMPLATE_INDEXES - present
    assert not missing, f"template indexes missing from {_TARGET_SCHEMA}: {missing}"
