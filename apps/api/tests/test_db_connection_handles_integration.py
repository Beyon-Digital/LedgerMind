"""INTEGRATION test for the two distinct connection handles (Req 1.1, 1.5).

This DB-backed test stands up a **real** PostgreSQL via Testcontainers and
exercises the engine registry built by :func:`finops_api.db.config.build_registry`
against two *distinct* configured databases — one standing in for the
``Global_Catalog`` and one for the ``Tenant_Storage_Pool``.

It confirms the Requirement 1 contract end to end:

* **Req 1.1** — both environments are *connectable*: a trivial statement
  (``SELECT 1``) succeeds on each of the two base engines.
* **Req 1.5** — the ``global_catalog_engine`` and ``tenant_pool_engine`` are
  **distinct handles** such that a statement issued on one is executed against
  its *own* configured database and not the other. This is proved two ways:
  ``SELECT current_database()`` on each handle returns that handle's own
  configured database name, and a table created only in one database is
  visible from that handle but invisible from the other.

The design uses two physically isolated environments. For this integration test
a single PostgreSQL container hosts two distinct databases, and the
``GLOBAL_CATALOG_*`` / ``TENANT_POOL_*`` environment variables are pointed at
those two distinct databases — satisfying "two independently addressable
PostgreSQL targets" without needing two containers.

Toolchain resilience: if Docker is unavailable in the environment, the test is
skipped rather than failed, mirroring the repo's existing integration tests
(e.g. ``test_cqrs_integration.py``).

Validates: Requirements 1.1, 1.5
"""

from __future__ import annotations

import asyncio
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

# Testcontainers + Docker are optional in constrained environments; skip cleanly
# when either the package or a running Docker daemon is absent.
testcontainers_postgres = pytest.importorskip(
    "testcontainers.postgres",
    reason="testcontainers[postgres] is required for the DB-backed integration test",
)
PostgresContainer = testcontainers_postgres.PostgresContainer

# The two distinct databases created inside the one container. Distinct names
# are what let ``SELECT current_database()`` prove each handle targets its own.
_GLOBAL_CATALOG_DB = "ledgermind_global_catalog"
_TENANT_POOL_DB = "ledgermind_tenant_pool"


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


async def _create_databases(admin_dsn: str) -> None:
    """Create the two distinct databases over an autocommit asyncpg connection.

    ``CREATE DATABASE`` cannot run inside a transaction block, so connect with
    raw asyncpg (which executes statements outside an implicit transaction) and
    issue the two ``CREATE DATABASE`` statements idempotently.
    """
    import asyncpg

    conn = await asyncpg.connect(admin_dsn)
    try:
        for db_name in (_GLOBAL_CATALOG_DB, _TENANT_POOL_DB):
            exists = await conn.fetchval(
                "SELECT 1 FROM pg_database WHERE datname = $1", db_name
            )
            if not exists:
                # Identifier is a module-local constant, not user input.
                await conn.execute(f'CREATE DATABASE "{db_name}"')
    finally:
        await conn.close()


@pytest.fixture(scope="module")
def postgres_with_two_dbs() -> Iterator[dict[str, str]]:
    """Start one PostgreSQL container hosting two distinct databases.

    Yields a mapping of connection parameters (host, port, user, password) and
    the two database names. Skips the test if Docker is not available.
    """
    if not _docker_available():
        pytest.skip("Docker is not available; skipping DB-backed integration test")

    with PostgresContainer("postgres:16-alpine") as postgres:
        host = postgres.get_container_host_ip()
        port = str(postgres.get_exposed_port(5432))
        user = postgres.username
        password = postgres.password
        default_db = postgres.dbname

        # Create the two distinct databases on the freshly started server.
        admin_dsn = f"postgresql://{user}:{password}@{host}:{port}/{default_db}"
        asyncio.run(_create_databases(admin_dsn))

        yield {
            "host": host,
            "port": port,
            "user": user,
            "password": password,
        }


@pytest.fixture
def _registry_env(
    postgres_with_two_dbs: dict[str, str], monkeypatch: pytest.MonkeyPatch
):
    """Point ``GLOBAL_CATALOG_*`` and ``TENANT_POOL_*`` at the two distinct DBs.

    Builds the registry via :func:`build_registry` (the production entry point)
    and disposes every pool on teardown.
    """
    params = postgres_with_two_dbs

    def _set(prefix: str, database: str) -> None:
        monkeypatch.setenv(f"{prefix}_HOST", params["host"])
        monkeypatch.setenv(f"{prefix}_PORT", params["port"])
        monkeypatch.setenv(f"{prefix}_DB", database)
        monkeypatch.setenv(f"{prefix}_USER", params["user"])
        monkeypatch.setenv(f"{prefix}_PASSWORD", params["password"])

    _set(GLOBAL_CATALOG_PREFIX, _GLOBAL_CATALOG_DB)
    _set(TENANT_POOL_PREFIX, _TENANT_POOL_DB)

    return build_registry()


async def test_both_environments_are_connectable(_registry_env) -> None:
    """Both base engines accept a trivial statement — both are connectable (Req 1.1)."""
    registry = _registry_env

    async with registry.global_catalog_engine.connect() as conn:
        assert (await conn.execute(text("SELECT 1"))).scalar_one() == 1

    async with registry.tenant_pool_engine.connect() as conn:
        assert (await conn.execute(text("SELECT 1"))).scalar_one() == 1

    await registry.dispose_all()


async def test_each_handle_targets_its_own_database(_registry_env) -> None:
    """``current_database()`` on each handle returns its own configured DB (Req 1.5)."""
    registry = _registry_env

    async with registry.global_catalog_engine.connect() as conn:
        global_db = (await conn.execute(text("SELECT current_database()"))).scalar_one()

    async with registry.tenant_pool_engine.connect() as conn:
        pool_db = (await conn.execute(text("SELECT current_database()"))).scalar_one()

    # Each handle executes against its own configured database…
    assert global_db == _GLOBAL_CATALOG_DB
    assert pool_db == _TENANT_POOL_DB
    # …and the two handles target *different* databases (not the same one).
    assert global_db != pool_db

    await registry.dispose_all()


async def test_statement_on_one_handle_does_not_reach_the_other(_registry_env) -> None:
    """A table created via one handle is invisible to the other handle (Req 1.5).

    This proves the handles are not aliases for a single target: DDL issued on
    the ``Global_Catalog`` engine lands only in its own database and cannot be
    observed through the ``Tenant_Storage_Pool`` engine, and vice versa.
    """
    registry = _registry_env

    # Create a marker table only in the Global_Catalog database.
    async with registry.global_catalog_engine.begin() as conn:
        await conn.execute(text("CREATE TABLE handle_marker_global (id int)"))

    # Create a different marker table only in the Tenant_Storage_Pool database.
    async with registry.tenant_pool_engine.begin() as conn:
        await conn.execute(text("CREATE TABLE handle_marker_pool (id int)"))

    def _exists_sql(table_name: str) -> text:
        return text(
            "SELECT EXISTS (SELECT 1 FROM information_schema.tables "
            f"WHERE table_name = '{table_name}')"
        )

    async with registry.global_catalog_engine.connect() as conn:
        global_sees_global = (await conn.execute(_exists_sql("handle_marker_global"))).scalar_one()
        global_sees_pool = (await conn.execute(_exists_sql("handle_marker_pool"))).scalar_one()

    async with registry.tenant_pool_engine.connect() as conn:
        pool_sees_pool = (await conn.execute(_exists_sql("handle_marker_pool"))).scalar_one()
        pool_sees_global = (await conn.execute(_exists_sql("handle_marker_global"))).scalar_one()

    # Each handle sees only the table created against its own database.
    assert global_sees_global is True
    assert pool_sees_pool is True
    # Neither handle can observe the other's table — strict target isolation.
    assert global_sees_pool is False
    assert pool_sees_global is False

    await registry.dispose_all()
