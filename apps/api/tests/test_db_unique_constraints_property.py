"""DB-backed property test for declared unique constraints.

# Feature: data-persistence-foundation, Property 4: Declared unique constraints reject duplicates

**Property:** for any row and any of the declared unique keys —
``users.email``, ``internal_dms.channel_key``,
``tenant_assignments.(user_id, tenant_id)``, and ``events.(aggregate_id, version)``
within one schema — inserting a first row succeeds and inserting a second row
sharing that key is rejected with a unique-constraint violation.

This stands up a **real** PostgreSQL via Testcontainers, applies both migration
sets once (``upgrade_global_catalog`` for the catalog tables and
``upgrade_tenant_template`` into a test schema for the ``events`` table), then
drives Hypothesis (≥100 iterations per key) to assert the contract for each of
the four declared unique keys:

* ``users.email`` (Req 3.3)
* ``internal_dms.channel_key`` (Req 3.5)
* ``tenant_assignments.(user_id, tenant_id)`` (Req 3.7 / 3.4)
* ``events.(aggregate_id, version)`` (Req 4.2 / 4.5)

For each example the work runs inside an explicit transaction that is rolled
back afterwards, so the first (accepted) insert never accumulates state across
Hypothesis iterations and the database stays usable. Each insert supplies a
fresh primary key (and, for ``events``, a fresh ``event_id``) so that *only* the
unique key under test can collide — the duplicate insert must therefore raise an
``asyncpg.exceptions.UniqueViolationError`` (the asyncpg form of a
``sqlalchemy.exc.IntegrityError`` unique violation).

Toolchain resilience: if Docker is unavailable the test is skipped rather than
failed, mirroring the repo's existing integration tests
(e.g. ``test_db_connection_handles_integration.py``).

**Validates: Requirements 3.3, 3.5, 3.7, 4.2, 4.5**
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

#: The per-tenant template schema the ``events`` table lives in for this test.
_TEMPLATE_SCHEMA = "tenant_test"


# ---------------------------------------------------------------------------
# Docker discovery helpers (mirrors test_db_connection_handles_integration.py)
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
# Module fixture: one container, both migration sets, one reusable connection
# ---------------------------------------------------------------------------


class _DbEnv:
    """A reusable event loop + asyncpg connection bound to the migrated DB."""

    def __init__(self, loop: asyncio.AbstractEventLoop, conn: asyncpg.Connection) -> None:
        self.loop = loop
        self.conn = conn

    def run(self, coro) -> object:
        """Drive ``coro`` to completion on the persistent loop."""
        return self.loop.run_until_complete(coro)


@pytest.fixture(scope="module")
def db_env() -> Iterator[_DbEnv]:
    """Start PostgreSQL once, apply both migration sets, yield a live connection.

    A single dedicated event loop owns both the migration run and the asyncpg
    connection that every Hypothesis example reuses. Keeping one loop for the
    whole module avoids the cross-event-loop pitfalls of ``asyncio.run`` per
    example (asyncpg connections are bound to the loop that created them).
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

        async def _setup() -> asyncpg.Connection:
            # Apply both migration sets through the production runner. The
            # catalog set enables uuid-ossp and creates the global_catalog
            # tables; the template set creates the events table in a test schema.
            engine = create_async_engine(async_url)
            try:
                await upgrade_global_catalog(engine)
                await upgrade_tenant_template(engine, _TEMPLATE_SCHEMA)
            finally:
                await engine.dispose()
            return await asyncpg.connect(raw_dsn)

        conn = loop.run_until_complete(_setup())
        env = _DbEnv(loop, conn)
        try:
            yield env
        finally:
            loop.run_until_complete(conn.close())
            loop.close()


# ---------------------------------------------------------------------------
# Insert helpers — each supplies fresh PKs so only the key under test collides
# ---------------------------------------------------------------------------


async def _expect_duplicate_rejected(conn: asyncpg.Connection, insert) -> None:
    """First insert succeeds; the duplicate raises a unique-constraint error.

    Runs inside a transaction that is always rolled back, so the accepted first
    insert leaves no residue across Hypothesis examples.
    """
    tr = conn.transaction()
    await tr.start()
    try:
        await insert()  # first row with the key — must succeed
        with pytest.raises(asyncpg.exceptions.UniqueViolationError):
            await insert()  # second row sharing the key — must be rejected
    finally:
        # The duplicate aborts the transaction; rollback is the recovery path
        # and also discards the accepted first insert.
        await tr.rollback()


async def _insert_user_email(conn: asyncpg.Connection, email: str) -> None:
    """Insert a users row with a fresh id but the given (shared) email."""
    await conn.execute(
        """
        INSERT INTO global_catalog.users
            (id, email, password_hash, first_name, last_name)
        VALUES ($1, $2, $3, $4, $5)
        """,
        uuid.uuid4(),
        email,
        "x" * 16,
        "First",
        "Last",
    )


async def _make_user(conn: asyncpg.Connection) -> uuid.UUID:
    """Insert a fresh user (satisfies FKs) and return its id."""
    uid = uuid.uuid4()
    await conn.execute(
        """
        INSERT INTO global_catalog.users
            (id, email, password_hash, first_name, last_name)
        VALUES ($1, $2, $3, $4, $5)
        """,
        uid,
        f"{uid}@example.test",
        "x" * 16,
        "First",
        "Last",
    )
    return uid


async def _make_tenant(conn: asyncpg.Connection) -> uuid.UUID:
    """Insert a fresh tenant (satisfies FKs) and return its id."""
    tid = uuid.uuid4()
    await conn.execute(
        """
        INSERT INTO global_catalog.tenants (id, name, target_schema_name)
        VALUES ($1, $2, $3)
        """,
        tid,
        "Acme",
        f"tenant_{tid.hex}"[:63],
    )
    return tid


# ---------------------------------------------------------------------------
# Hypothesis generators
# ---------------------------------------------------------------------------

# Printable ASCII text, free of NUL, that fits the VARCHAR(255) key columns.
_key_text = st.text(
    alphabet=st.characters(min_codepoint=33, max_codepoint=126),
    min_size=1,
    max_size=120,
)
# int4 domain for the events.version component of the unique key.
_versions = st.integers(min_value=0, max_value=2_000_000_000)

_HEALTH = [HealthCheck.function_scoped_fixture]


# ---------------------------------------------------------------------------
# Property: each declared unique key rejects a second row sharing the key
# ---------------------------------------------------------------------------


@settings(max_examples=100, deadline=None, suppress_health_check=_HEALTH)
@given(email=_key_text)
def test_users_email_unique(db_env: _DbEnv, email: str) -> None:
    """A second ``users`` row with an existing ``email`` is rejected (Req 3.3)."""

    async def _check() -> None:
        await _expect_duplicate_rejected(
            db_env.conn, lambda: _insert_user_email(db_env.conn, email)
        )

    db_env.run(_check())


@settings(max_examples=100, deadline=None, suppress_health_check=_HEALTH)
@given(channel_key=_key_text)
def test_internal_dms_channel_key_unique(db_env: _DbEnv, channel_key: str) -> None:
    """A second ``internal_dms`` row with an existing ``channel_key`` is rejected (Req 3.5)."""

    async def _check() -> None:
        conn = db_env.conn
        user_id = await _make_user(conn)

        async def _insert() -> None:
            await conn.execute(
                """
                INSERT INTO global_catalog.internal_dms
                    (id, channel_key, sender_id, recipient_id, encrypted_payload)
                VALUES ($1, $2, $3, $4, $5)
                """,
                uuid.uuid4(),
                channel_key,
                user_id,
                user_id,
                "ciphertext",
            )

        await _expect_duplicate_rejected(conn, _insert)

    db_env.run(_check())


@settings(max_examples=100, deadline=None, suppress_health_check=_HEALTH)
@given(data=st.data())
def test_tenant_assignments_user_tenant_unique(db_env: _DbEnv, data: st.DataObject) -> None:
    """A second assignment sharing ``(user_id, tenant_id)`` is rejected (Req 3.7)."""

    async def _check() -> None:
        conn = db_env.conn
        user_id = await _make_user(conn)
        tenant_id = await _make_tenant(conn)

        async def _insert() -> None:
            await conn.execute(
                """
                INSERT INTO global_catalog.tenant_assignments
                    (id, user_id, tenant_id, assigned_role, granted_scopes)
                VALUES ($1, $2, $3, $4::global_catalog.user_role, $5)
                """,
                uuid.uuid4(),
                user_id,
                tenant_id,
                "DATA_ENTRY",
                ["read"],
            )

        await _expect_duplicate_rejected(conn, _insert)

    db_env.run(_check())


@settings(max_examples=100, deadline=None, suppress_health_check=_HEALTH)
@given(aggregate_id=st.uuids(), version=_versions)
def test_events_aggregate_version_unique(
    db_env: _DbEnv, aggregate_id: uuid.UUID, version: int
) -> None:
    """A second ``events`` row sharing ``(aggregate_id, version)`` is rejected (Req 4.2/4.5)."""

    async def _check() -> None:
        conn = db_env.conn

        async def _insert() -> None:
            # Fresh event_id every time so only (aggregate_id, version) can collide.
            await conn.execute(
                f"""
                INSERT INTO "{_TEMPLATE_SCHEMA}".events
                    (event_id, aggregate_type, aggregate_id, version,
                     event_type, data, metadata)
                VALUES ($1, $2, $3, $4, $5, $6::jsonb, $7::jsonb)
                """,
                uuid.uuid4(),
                "Account",
                aggregate_id,
                version,
                "Created",
                "{}",
                "{}",
            )

        await _expect_duplicate_rejected(conn, _insert)

    db_env.run(_check())
