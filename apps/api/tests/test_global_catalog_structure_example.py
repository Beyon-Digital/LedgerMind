"""EXAMPLE structural assertions for the ``global_catalog`` schema.

After applying the ``global_catalog`` migration set into a **real** PostgreSQL
(stood up via Testcontainers), this test introspects ``information_schema`` and
``pg_catalog`` to assert the schema was materialized exactly as PRD §2.1 and the
design require. It is an EXAMPLE (structural) test — a single concrete, fully
applied schema is inspected for the specific objects, types, defaults, and
indexes the requirements name, complementing the DB-backed property tests that
exercise behavioral guarantees.

Coverage:

* **Req 3.1** — the ``uuid-ossp`` extension is enabled, the ``tenant_tier`` enum
  carries exactly ``{STARTUP_POOL, ENTERPRISE_SILO}`` and the ``user_role`` enum
  carries exactly the six PRD labels.
* **Req 3.2** — the ``tenants`` table has ``tier`` of type ``tenant_tier``
  defaulting to ``STARTUP_POOL``, a nullable ``db_connection_string``, a non-null
  ``target_schema_name``, and a non-null ``region`` defaulting to ``eastus2``.
* **Req 3.4** — the ``tenant_assignments`` table has ``assigned_role`` of type
  ``user_role``, a non-null ``granted_scopes`` of type ``TEXT[]``, and a UNIQUE
  constraint on the pair ``(user_id, tenant_id)``.
* **Req 3.6** — the ``idx_tenant_assignments_user`` and ``idx_internal_dms_channel``
  indexes exist in the ``global_catalog`` schema.

Toolchain resilience: if Docker is unavailable in the environment, the test is
skipped rather than failed, mirroring the repo's existing DB-backed tests
(e.g. ``test_db_connection_handles_integration.py``).

Validates: Requirements 3.1, 3.2, 3.4, 3.6
"""

from __future__ import annotations

import json
import os
import subprocess
from collections.abc import Iterator
from pathlib import Path

import pytest
from sqlalchemy import text

from finops_api.db.config import (
    GLOBAL_CATALOG_PREFIX,
    TENANT_POOL_PREFIX,
    build_registry,
)
from finops_api.db.migration_runner import upgrade_global_catalog

# Testcontainers + Docker are optional in constrained environments; skip cleanly
# when either the package or a running Docker daemon is absent.
testcontainers_postgres = pytest.importorskip(
    "testcontainers.postgres",
    reason="testcontainers[postgres] is required for the DB-backed structural test",
)
PostgresContainer = testcontainers_postgres.PostgresContainer

#: The fixed schema the ``global_catalog`` migration set materializes (PRD §2.1).
_SCHEMA = "global_catalog"


def _ensure_docker_host() -> None:
    """Resolve the active Docker socket into ``DOCKER_HOST`` when needed.

    The Docker Python SDK (used by Testcontainers) defaults to
    ``unix:///var/run/docker.sock``. On setups where the daemon listens on a
    non-default socket (Docker Desktop, Colima, rootless), that default is wrong
    even though the ``docker`` CLI works because it honors the active *context*.
    When ``DOCKER_HOST`` is unset and the default socket is missing, read the
    active context's host from ``docker context inspect`` and export it so the
    SDK and Testcontainers connect to the same daemon the CLI uses. A no-op on
    CI where the default socket exists.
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
def postgres_params() -> Iterator[dict[str, str]]:
    """Start one PostgreSQL container and yield its connection parameters.

    Skips the test module if Docker is not available.
    """
    if not _docker_available():
        pytest.skip("Docker is not available; skipping DB-backed structural test")

    with PostgresContainer("postgres:16-alpine") as postgres:
        yield {
            "host": postgres.get_container_host_ip(),
            "port": str(postgres.get_exposed_port(5432)),
            "user": postgres.username,
            "password": postgres.password,
            "database": postgres.dbname,
        }


@pytest.fixture
async def catalog_engine(
    postgres_params: dict[str, str], monkeypatch: pytest.MonkeyPatch
):
    """Build the registry, apply ``global_catalog``, and yield its engine.

    Both ``GLOBAL_CATALOG_*`` and ``TENANT_POOL_*`` are required by
    :func:`build_registry`; here both point at the single container database
    since this structural test only inspects the catalog engine. The migration
    set creates the ``global_catalog`` schema, so a fresh database is enough.
    """
    params = postgres_params

    def _set(prefix: str) -> None:
        monkeypatch.setenv(f"{prefix}_HOST", params["host"])
        monkeypatch.setenv(f"{prefix}_PORT", params["port"])
        monkeypatch.setenv(f"{prefix}_DB", params["database"])
        monkeypatch.setenv(f"{prefix}_USER", params["user"])
        monkeypatch.setenv(f"{prefix}_PASSWORD", params["password"])

    _set(GLOBAL_CATALOG_PREFIX)
    _set(TENANT_POOL_PREFIX)

    registry = build_registry()
    await upgrade_global_catalog(registry.global_catalog_engine)
    try:
        yield registry.global_catalog_engine
    finally:
        await registry.dispose_all()


async def _enum_labels(engine, enum_name: str) -> set[str]:
    """Return the set of labels for ``enum_name`` in the ``global_catalog`` schema."""
    async with engine.connect() as conn:
        rows = await conn.execute(
            text(
                "SELECT e.enumlabel "
                "FROM pg_type t "
                "JOIN pg_enum e ON e.enumtypid = t.oid "
                "JOIN pg_namespace n ON n.oid = t.typnamespace "
                "WHERE t.typname = :enum_name AND n.nspname = :schema"
            ),
            {"enum_name": enum_name, "schema": _SCHEMA},
        )
        return {row[0] for row in rows}


async def test_uuid_ossp_extension_and_enums(catalog_engine) -> None:
    """``uuid-ossp`` is enabled and both enums carry exactly their PRD labels (Req 3.1)."""
    engine = catalog_engine

    async with engine.connect() as conn:
        ext = (
            await conn.execute(
                text("SELECT 1 FROM pg_extension WHERE extname = 'uuid-ossp'")
            )
        ).first()
    assert ext is not None, "uuid-ossp extension should be enabled (Req 3.1)"

    assert await _enum_labels(engine, "tenant_tier") == {
        "STARTUP_POOL",
        "ENTERPRISE_SILO",
    }
    assert await _enum_labels(engine, "user_role") == {
        "SYSTEM_ADMIN",
        "COMPANY_OWNER",
        "FINANCE_MANAGER",
        "DATA_ENTRY",
        "EXTERNAL_AUDITOR",
        "CA_PARTNER",
    }


async def test_tenants_column_types_and_defaults(catalog_engine) -> None:
    """``tenants`` column types, nullability, and defaults match PRD §2.1 (Req 3.2)."""
    engine = catalog_engine

    async with engine.connect() as conn:
        rows = await conn.execute(
            text(
                "SELECT column_name, is_nullable, data_type, udt_name, column_default "
                "FROM information_schema.columns "
                "WHERE table_schema = :schema AND table_name = 'tenants'"
            ),
            {"schema": _SCHEMA},
        )
        cols = {row[0]: row for row in rows}

    # tier: tenant_tier enum, NOT NULL, defaulting to STARTUP_POOL.
    tier = cols["tier"]
    assert tier.is_nullable == "NO"
    assert tier.data_type == "USER-DEFINED"
    assert tier.udt_name == "tenant_tier"
    assert "STARTUP_POOL" in (tier.column_default or "")

    # db_connection_string: nullable (only ENTERPRISE_SILO tenants populate it).
    assert cols["db_connection_string"].is_nullable == "YES"

    # target_schema_name: NOT NULL.
    assert cols["target_schema_name"].is_nullable == "NO"

    # region: NOT NULL, defaulting to eastus2.
    region = cols["region"]
    assert region.is_nullable == "NO"
    assert "eastus2" in (region.column_default or "")


async def test_tenant_assignments_shape(catalog_engine) -> None:
    """``tenant_assignments`` has the expected columns and unique constraint (Req 3.4)."""
    engine = catalog_engine

    async with engine.connect() as conn:
        col_rows = await conn.execute(
            text(
                "SELECT column_name, is_nullable, data_type, udt_name "
                "FROM information_schema.columns "
                "WHERE table_schema = :schema AND table_name = 'tenant_assignments'"
            ),
            {"schema": _SCHEMA},
        )
        cols = {row[0]: row for row in col_rows}

    # assigned_role: user_role enum.
    assert cols["assigned_role"].data_type == "USER-DEFINED"
    assert cols["assigned_role"].udt_name == "user_role"

    # granted_scopes: non-null TEXT[] (information_schema reports ARRAY / _text).
    granted = cols["granted_scopes"]
    assert granted.is_nullable == "NO"
    assert granted.data_type == "ARRAY"
    assert granted.udt_name == "_text"

    # UNIQUE constraint on the (user_id, tenant_id) pair.
    async with engine.connect() as conn:
        unique_cols = await conn.execute(
            text(
                "SELECT kcu.column_name "
                "FROM information_schema.table_constraints tc "
                "JOIN information_schema.key_column_usage kcu "
                "  ON tc.constraint_name = kcu.constraint_name "
                "  AND tc.constraint_schema = kcu.constraint_schema "
                "WHERE tc.table_schema = :schema "
                "  AND tc.table_name = 'tenant_assignments' "
                "  AND tc.constraint_type = 'UNIQUE' "
                "  AND tc.constraint_name = 'unique_user_tenant_assignment' "
                "ORDER BY kcu.column_name"
            ),
            {"schema": _SCHEMA},
        )
        pair = {row[0] for row in unique_cols}

    assert pair == {"user_id", "tenant_id"}


async def test_catalog_indexes_exist(catalog_engine) -> None:
    """The two named catalog indexes exist in ``global_catalog`` (Req 3.6)."""
    engine = catalog_engine

    async with engine.connect() as conn:
        rows = await conn.execute(
            text(
                "SELECT indexname FROM pg_indexes WHERE schemaname = :schema"
            ),
            {"schema": _SCHEMA},
        )
        indexes = {row[0] for row in rows}

    assert "idx_tenant_assignments_user" in indexes
    assert "idx_internal_dms_channel" in indexes
