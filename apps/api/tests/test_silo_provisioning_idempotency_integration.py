"""INTEGRATION test for enterprise-silo provisioning and idempotency.

This DB-backed INTEGRATION test stands up a **real** PostgreSQL via
Testcontainers and drives
:func:`finops_api.db.provisioning.schema_provisioner.provision_enterprise_silo_tenant`
end to end against three concrete scenarios drawn from Requirement 7:

* **Req 7.1 — provisioning succeeds.** A first
  ``provision_enterprise_silo_tenant`` call returns ``success`` and creates a
  brand-new dedicated database (named by ``silo_dsn``) that ``CREATE DATABASE``
  brings into existence over an autocommit admin connection.
* **Req 7.2 — the silo holds the template and the DSN is recorded.** The new
  database's ``public`` schema contains the four ``Tenant_Schema_Template``
  tables (``events``, ``chart_of_accounts``, ``projected_ledger_entries``,
  ``bridge_messages``), and ``global_catalog.tenants.db_connection_string`` for
  the tenant equals ``silo_dsn`` — written **only after** the template applied.
* **Req 7.4 — a second run is a success no-op.** Re-invoking against the
  already-provisioned silo returns ``success`` with no error, the database still
  holds the four template tables, and the recorded ``db_connection_string`` is
  unchanged.

The testcontainers default ``postgres`` superuser holds ``CREATEDB``, so it
doubles as the elevated admin role the silo path needs: ``admin_dsn`` connects to
the container's default maintenance database (used solely for the autocommit
``CREATE DATABASE``), while ``silo_dsn`` names a **new** database the provisioner
creates. The ``EngineRegistry`` wires the single container as both the
``global_catalog_engine`` and ``tenant_pool_engine`` (Req 7 concerns the silo
database/template/routing, not pool separation); the silo engine is resolved
lazily by the registry from ``silo_dsn``.

Toolchain resilience: if Docker is unavailable the test is skipped rather than
failed, mirroring the repo's existing DB-backed tests.

Validates: Requirements 7.1, 7.2, 7.4
"""

from __future__ import annotations

import json
import os
import subprocess
from collections.abc import Iterator
from pathlib import Path
from uuid import uuid4

import pytest
from sqlalchemy import text
from sqlalchemy.ext.asyncio import create_async_engine

from finops_api.db.config import EngineRegistry
from finops_api.db.migration_runner import upgrade_global_catalog
from finops_api.db.provisioning.schema_provisioner import (
    provision_enterprise_silo_tenant,
)

# Testcontainers + Docker are optional in constrained environments; skip cleanly
# when either the package or a running Docker daemon is absent.
testcontainers_postgres = pytest.importorskip(
    "testcontainers.postgres",
    reason="testcontainers[postgres] is required for the DB-backed integration test",
)
PostgresContainer = testcontainers_postgres.PostgresContainer

import asyncpg  # noqa: E402  (imported after the optional-dependency guard above)

#: The four canonical Tenant_Schema_Template tables (PRD §2.2).
_TEMPLATE_TABLES = frozenset(
    {"events", "chart_of_accounts", "projected_ledger_entries", "bridge_messages"}
)
#: The silo's tenant tables live in the conventional ``public`` schema.
_SILO_SCHEMA = "public"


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
# Container fixture
# ---------------------------------------------------------------------------


@pytest.fixture(scope="module")
def postgres_params() -> Iterator[dict[str, str]]:
    """Start one PostgreSQL container and yield its connection parameters.

    Skips the module if Docker is not available. The container's default
    ``postgres`` user is a superuser (holds ``CREATEDB``), so it serves as the
    admin role the silo path's ``CREATE DATABASE`` requires.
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


def _raw_dsn(params: dict[str, str], database: str) -> str:
    """Build a raw asyncpg DSN for ``database`` on the container."""
    return (
        f"postgresql://{params['user']}:{params['password']}"
        f"@{params['host']}:{params['port']}/{database}"
    )


# ---------------------------------------------------------------------------
# Introspection helpers
# ---------------------------------------------------------------------------


async def _tables_in_silo_public(params: dict[str, str], db_name: str) -> set[str]:
    """Return the base table names in the silo database's ``public`` schema."""
    conn = await asyncpg.connect(_raw_dsn(params, db_name))
    try:
        rows = await conn.fetch(
            """
            SELECT table_name
            FROM information_schema.tables
            WHERE table_schema = $1 AND table_type = 'BASE TABLE'
            """,
            _SILO_SCHEMA,
        )
        return {r["table_name"] for r in rows}
    finally:
        await conn.close()


async def _database_exists(params: dict[str, str], db_name: str) -> bool:
    """Return ``True`` if a database named ``db_name`` exists on the server."""
    conn = await asyncpg.connect(_raw_dsn(params, params["database"]))
    try:
        return bool(
            await conn.fetchval(
                "SELECT 1 FROM pg_database WHERE datname = $1", db_name
            )
        )
    finally:
        await conn.close()


# ---------------------------------------------------------------------------
# INTEGRATION test: end-to-end silo provisioning + idempotency (Req 7.1/7.2/7.4)
# ---------------------------------------------------------------------------


async def test_silo_provisioning_and_idempotency(postgres_params) -> None:
    """Provision a silo end to end, then confirm a second run is a no-op (Req 7.1, 7.2, 7.4)."""
    params = postgres_params

    # A fresh, SQL-safe database name the provisioner will CREATE; never input.
    silo_db = f"silo_{uuid4().hex}"
    silo_dsn = _async_url(params, silo_db)
    # The admin DSN targets the container's default maintenance database; its
    # superuser holds CREATEDB, exactly what CREATE DATABASE needs.
    admin_dsn = _async_url(params, params["database"])

    tenant_id = uuid4()

    catalog_engine = create_async_engine(_async_url(params, params["database"]))
    registry = EngineRegistry(
        global_catalog_engine=catalog_engine, tenant_pool_engine=catalog_engine
    )

    try:
        # Catalog lives in the default database; apply it once.
        await upgrade_global_catalog(catalog_engine)

        # Seed an ENTERPRISE_SILO tenant row with a placeholder schema name and a
        # NULL db_connection_string — provisioning records the DSN only on success.
        async with catalog_engine.begin() as conn:
            await conn.execute(
                text(
                    "INSERT INTO global_catalog.tenants "
                    "(id, name, tier, target_schema_name, db_connection_string) "
                    "VALUES (:id, :name, 'ENTERPRISE_SILO', :schema, NULL)"
                ),
                {
                    "id": tenant_id,
                    "name": f"enterprise-{silo_db}",
                    "schema": "placeholder",
                },
            )

        # The silo database must not exist before provisioning.
        assert await _database_exists(params, silo_db) is False

        # --- First provisioning run (Req 7.1, 7.2) -----------------------
        first = await provision_enterprise_silo_tenant(
            registry,
            catalog_engine,
            tenant_id=tenant_id,
            silo_dsn=silo_dsn,
            admin_dsn=admin_dsn,
        )
        assert first.success, f"first provisioning failed: {first.error!r}"

        # The dedicated database now exists and holds the four template tables.
        assert await _database_exists(params, silo_db) is True
        tables = await _tables_in_silo_public(params, silo_db)
        assert _TEMPLATE_TABLES <= tables, (
            f"silo {silo_db!r} public schema missing template tables: "
            f"{sorted(_TEMPLATE_TABLES - tables)}"
        )

        # db_connection_string was recorded after success and equals silo_dsn (Req 7.2).
        async with catalog_engine.connect() as conn:
            recorded = (
                await conn.execute(
                    text(
                        "SELECT db_connection_string FROM global_catalog.tenants "
                        "WHERE id = :id"
                    ),
                    {"id": tenant_id},
                )
            ).scalar_one()
        assert recorded == silo_dsn, (
            f"recorded DSN {recorded!r} != silo_dsn {silo_dsn!r}"
        )

        # --- Second provisioning run is a success no-op (Req 7.4) --------
        second = await provision_enterprise_silo_tenant(
            registry,
            catalog_engine,
            tenant_id=tenant_id,
            silo_dsn=silo_dsn,
            admin_dsn=admin_dsn,
        )
        assert second.success, f"second provisioning failed: {second.error!r}"
        assert second.error is None

        # The database still holds exactly the four template tables (unchanged).
        tables_after = await _tables_in_silo_public(params, silo_db)
        assert _TEMPLATE_TABLES <= tables_after, (
            f"silo {silo_db!r} lost template tables on re-run: "
            f"{sorted(_TEMPLATE_TABLES - tables_after)}"
        )
        assert tables_after == tables, (
            "table set changed across idempotent re-run: "
            f"{sorted(tables_after.symmetric_difference(tables))}"
        )

        # db_connection_string is unchanged after the no-op re-run (Req 7.4).
        async with catalog_engine.connect() as conn:
            recorded_after = (
                await conn.execute(
                    text(
                        "SELECT db_connection_string FROM global_catalog.tenants "
                        "WHERE id = :id"
                    ),
                    {"id": tenant_id},
                )
            ).scalar_one()
        assert recorded_after == recorded, (
            f"db_connection_string changed on re-run: {recorded!r} -> {recorded_after!r}"
        )
    finally:
        # Dispose every engine (the two bases coincide here, plus the cached silo
        # engine), then drop the silo database to leave the container clean.
        await registry.dispose_all()
        admin = await asyncpg.connect(_raw_dsn(params, params["database"]))
        try:
            await admin.execute(
                f'DROP DATABASE IF EXISTS "{silo_db}" WITH (FORCE)'
            )
        finally:
            await admin.close()
