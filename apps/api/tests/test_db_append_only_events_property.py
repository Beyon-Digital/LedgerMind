"""DB-backed property test for the append-only event log.

# Feature: data-persistence-foundation, Property 5: Event log is append-only

**Property:** within a tenant schema whose ``events`` table carries the
``events_append_only`` trigger, a fresh ``(aggregate_id, version)`` row insert
is *accepted* (Req 5.1), while *every* ``UPDATE`` and *every* ``DELETE``
targeting that existing row is *rejected* and leaves the row present and
unchanged (Req 5.2, 5.3).

This stands up a **real** PostgreSQL via Testcontainers, applies the
``tenant_template`` migration set into a test schema (which creates the
``events`` table together with the ``reject_event_mutation()`` function and the
``events_append_only`` ``BEFORE UPDATE OR DELETE`` trigger), then drives
Hypothesis (≥100 iterations) to assert the contract.

For each Hypothesis example:

* a fresh ``(aggregate_id, version)`` row is INSERTed inside a savepoint and the
  insert succeeds — the row's full contents are read back as the baseline
  (Req 5.1);
* an ``UPDATE`` against that row is attempted inside a nested savepoint; it must
  raise an ``asyncpg.exceptions.RestrictViolationError`` (the asyncpg form of
  the ``restrict_violation`` ERRCODE the trigger raises with). The savepoint is
  rolled back and the row is re-read and asserted byte-for-byte unchanged and
  still present (Req 5.2);
* a ``DELETE`` against that row is attempted the same way; it must likewise
  raise, and after rollback-to-savepoint the row is asserted still present and
  unchanged (Req 5.3).

Transaction structure: every example runs inside an outer transaction that is
rolled back at the end, so the accepted INSERT never accumulates state across
iterations. A raised statement aborts to the *enclosing savepoint* only — the
UPDATE/DELETE attempts each run in their own nested savepoint that is rolled
back, leaving the committed-to-savepoint INSERT intact so the row can be
re-queried and verified.

Toolchain resilience: if Docker is unavailable the test is skipped rather than
failed, mirroring the repo's existing integration/property tests
(e.g. ``test_db_unique_constraints_property.py``).

**Validates: Requirements 5.1, 5.2, 5.3**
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
# Module fixture: one container, the template migration set, one connection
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
    """Start PostgreSQL once, apply the template set, yield a live connection.

    A single dedicated event loop owns both the migration run and the asyncpg
    connection that every Hypothesis example reuses. Keeping one loop for the
    whole module avoids the cross-event-loop pitfalls of ``asyncio.run`` per
    example (asyncpg connections are bound to the loop that created them).

    The catalog set is applied first so the ``uuid-ossp`` extension exists; the
    template set then creates the ``events`` table plus the append-only trigger
    into ``_TEMPLATE_SCHEMA``.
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
# Helpers
# ---------------------------------------------------------------------------


async def _insert_event(
    conn: asyncpg.Connection, aggregate_id: uuid.UUID, version: int
) -> uuid.UUID:
    """INSERT a fresh events row and return its generated ``event_id`` (Req 5.1)."""
    event_id = uuid.uuid4()
    await conn.execute(
        f"""
        INSERT INTO "{_TEMPLATE_SCHEMA}".events
            (event_id, aggregate_type, aggregate_id, version,
             event_type, data, metadata)
        VALUES ($1, $2, $3, $4, $5, $6::jsonb, $7::jsonb)
        """,
        event_id,
        "Account",
        aggregate_id,
        version,
        "Created",
        "{}",
        "{}",
    )
    return event_id


async def _fetch_row(conn: asyncpg.Connection, event_id: uuid.UUID):
    """Return the full events row for ``event_id`` (or ``None`` if absent)."""
    return await conn.fetchrow(
        f'SELECT * FROM "{_TEMPLATE_SCHEMA}".events WHERE event_id = $1',
        event_id,
    )


# ---------------------------------------------------------------------------
# Hypothesis generators — a fresh (aggregate_id, version) per example
# ---------------------------------------------------------------------------

_versions = st.integers(min_value=0, max_value=2_000_000_000)

_HEALTH = [HealthCheck.function_scoped_fixture]


# ---------------------------------------------------------------------------
# Property: INSERT accepted; every UPDATE/DELETE rejected, row left unchanged
# ---------------------------------------------------------------------------


@settings(max_examples=100, deadline=None, suppress_health_check=_HEALTH)
@given(aggregate_id=st.uuids(), version=_versions, new_version=_versions)
def test_events_are_append_only(
    db_env: _DbEnv,
    aggregate_id: uuid.UUID,
    version: int,
    new_version: int,
) -> None:
    """Fresh insert accepted; UPDATE and DELETE rejected, row unchanged (Req 5.1-5.3)."""

    async def _check() -> None:
        conn = db_env.conn
        outer = conn.transaction()
        await outer.start()
        try:
            # --- Req 5.1: a fresh (aggregate_id, version) insert is accepted ---
            event_id = await _insert_event(conn, aggregate_id, version)
            baseline = await _fetch_row(conn, event_id)
            assert baseline is not None, "fresh event insert must be accepted"

            # --- Req 5.2: every UPDATE on the row is rejected, row unchanged ---
            sp_update = conn.transaction()
            await sp_update.start()  # nested savepoint
            try:
                with pytest.raises(asyncpg.exceptions.RestrictViolationError):
                    await conn.execute(
                        f'UPDATE "{_TEMPLATE_SCHEMA}".events '
                        "SET version = $1 WHERE event_id = $2",
                        new_version,
                        event_id,
                    )
            finally:
                # The raised statement aborted to this savepoint; roll back to
                # restore the committed-to-savepoint INSERT for re-verification.
                await sp_update.rollback()

            after_update = await _fetch_row(conn, event_id)
            assert after_update is not None, "row must remain present after rejected UPDATE"
            assert dict(after_update) == dict(baseline), "rejected UPDATE must leave row unchanged"

            # --- Req 5.3: every DELETE on the row is rejected, row present ---
            sp_delete = conn.transaction()
            await sp_delete.start()  # nested savepoint
            try:
                with pytest.raises(asyncpg.exceptions.RestrictViolationError):
                    await conn.execute(
                        f'DELETE FROM "{_TEMPLATE_SCHEMA}".events WHERE event_id = $1',
                        event_id,
                    )
            finally:
                await sp_delete.rollback()

            after_delete = await _fetch_row(conn, event_id)
            assert after_delete is not None, "row must remain present after rejected DELETE"
            assert dict(after_delete) == dict(baseline), "rejected DELETE must leave row unchanged"
        finally:
            # Discard the accepted INSERT so examples never accumulate state.
            await outer.rollback()

    db_env.run(_check())
