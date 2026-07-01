"""DB-backed property test rejecting invalid ``tenants.tier`` enum values.

# Feature: data-persistence-foundation, Property 15: Invalid tier enum value is rejected

**Property:** *For any* string not in ``{STARTUP_POOL, ENTERPRISE_SILO}``,
inserting it as ``tenants.tier`` is rejected with an invalid-enum-value error.

This stands up a **real** PostgreSQL via Testcontainers, applies the
``Global_Catalog`` migration set once through the production runner
(``upgrade_global_catalog``) so that the ``global_catalog.tenants`` table and the
``global_catalog.tenant_tier`` enum both exist, then drives Hypothesis
(≥100 iterations) over arbitrary strings constrained to be **outside** the two
legal enum labels.

Each example inserts a ``tenants`` row supplying the required NOT NULL columns
(``name`` and ``target_schema_name``) plus the candidate ``tier`` value cast to
the enum (``$tier::global_catalog.tenant_tier``). PostgreSQL rejects any value
that is not a declared label of the enum: asyncpg surfaces this as
:class:`asyncpg.exceptions.InvalidTextRepresentationError` (a ``DataError``),
which is exactly the invalid-enum-value error the contract requires. Crucially,
this includes the empty string and case variants such as ``startup_pool`` —
enum labels are case-sensitive, so those are *not* valid and must be rejected.

Every example runs inside an explicit transaction that is always rolled back so
no state accumulates across Hypothesis iterations and the connection stays
usable (a failed cast aborts the transaction; rollback is the recovery path).

Toolchain resilience: if Docker is unavailable the test is skipped rather than
failed, mirroring the repo's existing DB-backed integration/property tests.

**Validates: Requirements 3.8**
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
from hypothesis import HealthCheck, assume, example, given, settings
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

#: The two — and only two — legal labels of the ``tenant_tier`` enum.
_VALID_TIERS = frozenset({"STARTUP_POOL", "ENTERPRISE_SILO"})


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
# Module fixture: one container, the catalog migration, one reusable connection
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
    """Start PostgreSQL once, apply the catalog migration, yield a live connection.

    A single dedicated event loop owns both the migration run and the asyncpg
    connection every Hypothesis example reuses. Keeping one loop for the whole
    module avoids the cross-event-loop pitfalls of ``asyncio.run`` per example
    (asyncpg connections are bound to the loop that created them).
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
            # Apply the catalog migration set through the production runner so the
            # global_catalog.tenants table and the tenant_tier enum exist.
            engine = create_async_engine(async_url)
            try:
                await upgrade_global_catalog(engine)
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
# Insert helper — supplies required NOT NULL columns + the candidate tier cast
# ---------------------------------------------------------------------------


async def _expect_invalid_tier_rejected(conn: asyncpg.Connection, tier: str) -> None:
    """Inserting ``tier`` (cast to the enum) must raise an invalid-enum error.

    Runs inside a transaction that is always rolled back. A bad enum cast aborts
    the transaction, so the rollback is both the recovery path and the guarantee
    that no residue leaks into the next Hypothesis example.
    """
    tid = uuid.uuid4()
    tr = conn.transaction()
    await tr.start()
    try:
        with pytest.raises(asyncpg.exceptions.InvalidTextRepresentationError):
            await conn.execute(
                """
                INSERT INTO global_catalog.tenants
                    (id, name, tier, target_schema_name)
                VALUES ($1, $2, $3::global_catalog.tenant_tier, $4)
                """,
                tid,
                "Acme",
                tier,
                f"tenant_{tid.hex}"[:63],
            )
    finally:
        await tr.rollback()


# ---------------------------------------------------------------------------
# Hypothesis generator: arbitrary strings constrained OUT of the legal labels
# ---------------------------------------------------------------------------

# Arbitrary text including the empty string; NUL is excluded because PostgreSQL
# text cannot contain it (a NUL would raise a different, unrelated error).
_invalid_tier = st.text(
    alphabet=st.characters(min_codepoint=1, max_codepoint=0x10FFFF, blacklist_categories=("Cs",)),
    min_size=0,
    max_size=64,
).filter(lambda s: s not in _VALID_TIERS)

_HEALTH = [HealthCheck.function_scoped_fixture]


# ---------------------------------------------------------------------------
# Property 15: any string outside {STARTUP_POOL, ENTERPRISE_SILO} is rejected
# ---------------------------------------------------------------------------


@settings(max_examples=150, deadline=None, suppress_health_check=_HEALTH)
@given(tier=_invalid_tier)
# Edge cases the contract calls out explicitly: the empty string and case
# variants of the legal labels are NOT valid enum members (labels are
# case-sensitive) and so must also be rejected.
@example(tier="")
@example(tier="startup_pool")
@example(tier="Startup_Pool")
@example(tier="enterprise_silo")
@example(tier="STARTUP_POOL ")
@example(tier=" STARTUP_POOL")
@example(tier="STARTUPPOOL")
@example(tier="UNKNOWN_TIER")
def test_invalid_tier_enum_rejected(db_env: _DbEnv, tier: str) -> None:
    """A ``tenants`` insert with a tier outside the enum is rejected (Req 3.8)."""
    assume(tier not in _VALID_TIERS)

    async def _check() -> None:
        await _expect_invalid_tier_rejected(db_env.conn, tier)

    db_env.run(_check())
