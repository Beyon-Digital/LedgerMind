"""DB-backed property test for exact ``Decimal`` money round-trips.

# Feature: data-persistence-foundation, Property 6: Money round-trips as exact Decimal

**Property:** for any decimal across the ``NUMERIC(28, 4)`` domain (up to 24
integer digits and up to 4 fractional digits, both signs, including extreme
magnitudes), writing the value into a ``Money_Column`` and reading it back
yields a Python :class:`decimal.Decimal` *equal to the value quantized to four
fractional digits* — and never a binary floating-point value (Req 4.3, 4.6).

This stands up a **real** PostgreSQL via Testcontainers, applies the
``global_catalog`` set (for the ``uuid-ossp`` extension) and the
``tenant_template`` set into a test schema (which creates
``chart_of_accounts`` whose ``current_balance`` is the ``NUMERIC(28, 4)``
``Money_Column``), then drives Hypothesis (≥100 iterations) to assert the
contract.

The round-trip is exercised through the **SQLAlchemy Core engine** using the
production :data:`finops_api.db.tables.chart_of_accounts` table — whose
``current_balance`` column is declared ``Numeric(28, 4, asdecimal=True)`` — so
the assertion validates the real ``asdecimal`` code path (Core returns a
``Decimal``, not a float). Unqualified template names resolve into the test
schema via the engine's ``schema_translate_map`` execution option, mirroring how
the runtime routes a tenant. ``chart_of_accounts.current_balance`` is chosen
because it carries no foreign keys, so each example only needs a fresh primary
key and a unique ``account_number``.

For each Hypothesis example the insert + read-back runs inside a transaction that
is rolled back afterwards, so the unique ``account_number`` never accumulates
state across iterations.

Toolchain resilience: if Docker is unavailable the test is skipped rather than
failed, mirroring the repo's existing DB-backed property tests
(e.g. ``test_db_unique_constraints_property.py``).

**Validates: Requirements 4.3, 4.6**
"""

from __future__ import annotations

import asyncio
import json
import os
import subprocess
import uuid
from collections.abc import Iterator
from decimal import Decimal
from pathlib import Path

import pytest
from hypothesis import HealthCheck, given, settings
from hypothesis import strategies as st
from sqlalchemy import select
from sqlalchemy.ext.asyncio import AsyncEngine, create_async_engine

from finops_api.db.migration_runner import (
    upgrade_global_catalog,
    upgrade_tenant_template,
)
from finops_api.db.tables import chart_of_accounts

# Testcontainers + Docker are optional in constrained environments; skip cleanly
# when either the package or a running Docker daemon is absent.
testcontainers_postgres = pytest.importorskip(
    "testcontainers.postgres",
    reason="testcontainers[postgres] is required for the DB-backed property test",
)
PostgresContainer = testcontainers_postgres.PostgresContainer

#: The per-tenant template schema the ``chart_of_accounts`` table lives in.
_TEMPLATE_SCHEMA = "tenant_test"

#: The four-fractional-digit quantum of the ``NUMERIC(28, 4)`` domain.
_QUANTUM = Decimal("0.0001")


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
# Module fixture: one container, both migration sets, one reusable engine
# ---------------------------------------------------------------------------


class _DbEnv:
    """A reusable event loop + SQLAlchemy async engine bound to the migrated DB.

    The engine carries a ``schema_translate_map`` execution option so that the
    unqualified template ``chart_of_accounts`` resolves into ``_TEMPLATE_SCHEMA``
    — exactly the production routing mechanism — while the Core ``Numeric`` type
    drives the ``asdecimal`` round-trip under test.
    """

    def __init__(self, loop: asyncio.AbstractEventLoop, engine: AsyncEngine) -> None:
        self.loop = loop
        self.engine = engine

    def run(self, coro) -> object:
        """Drive ``coro`` to completion on the persistent loop."""
        return self.loop.run_until_complete(coro)


@pytest.fixture(scope="module")
def db_env() -> Iterator[_DbEnv]:
    """Start PostgreSQL once, apply both migration sets, yield a live engine.

    A single dedicated event loop owns both the migration run and the async
    engine that every Hypothesis example reuses. Keeping one loop for the whole
    module avoids the cross-event-loop pitfalls of ``asyncio.run`` per example
    (async engine connections are bound to the loop that created them).

    The catalog set is applied first so the ``uuid-ossp`` extension exists; the
    template set then creates ``chart_of_accounts`` (with the ``NUMERIC(28, 4)``
    ``current_balance`` money column) into ``_TEMPLATE_SCHEMA``.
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

        loop = asyncio.new_event_loop()

        async def _setup() -> AsyncEngine:
            # Apply both migration sets through the production runner.
            migration_engine = create_async_engine(async_url)
            try:
                await upgrade_global_catalog(migration_engine)
                await upgrade_tenant_template(migration_engine, _TEMPLATE_SCHEMA)
            finally:
                await migration_engine.dispose()
            # The round-trip engine routes unqualified template names into the
            # test schema, mirroring the runtime Connection_Resolver.
            return create_async_engine(
                async_url,
                execution_options={"schema_translate_map": {None: _TEMPLATE_SCHEMA}},
            )

        engine = loop.run_until_complete(_setup())
        env = _DbEnv(loop, engine)
        try:
            yield env
        finally:
            loop.run_until_complete(engine.dispose())
            loop.close()


# ---------------------------------------------------------------------------
# Hypothesis generator — the full NUMERIC(28, 4) domain, exactly representable
# ---------------------------------------------------------------------------


@st.composite
def money_decimals(draw: st.DrawFn) -> Decimal:
    """Draw a ``Decimal`` spanning the ``NUMERIC(28, 4)`` domain.

    NUMERIC(28, 4) stores 28 significant digits with scale 4 — up to 24 integer
    digits and 4 fractional digits. Each value is built from a signed unscaled
    integer with up to ``24 + places`` digits, scaled down by ``places ∈ 0..4``
    fractional digits, so the result has at most 24 integer digits and at most 4
    fractional digits (both signs, including extreme magnitudes). Because every
    value already fits in four fractional digits, quantizing to ``0.0001`` is
    exact (no rounding), keeping the property's equality assertion unambiguous.
    """
    places = draw(st.integers(min_value=0, max_value=4))
    max_unscaled = 10 ** (24 + places) - 1
    unscaled = draw(st.integers(min_value=-max_unscaled, max_value=max_unscaled))
    return Decimal(unscaled).scaleb(-places)


_HEALTH = [HealthCheck.function_scoped_fixture]


# ---------------------------------------------------------------------------
# Property: a Money_Column round-trips as an exact Decimal, never a float
# ---------------------------------------------------------------------------


@settings(max_examples=200, deadline=None, suppress_health_check=_HEALTH)
@given(value=money_decimals())
def test_money_roundtrips_as_exact_decimal(db_env: _DbEnv, value: Decimal) -> None:
    """A ``Money_Column`` value reads back as an exact ``Decimal`` (Req 4.3, 4.6)."""
    expected = value.quantize(_QUANTUM)

    async def _check() -> None:
        # ``account_number`` is UNIQUE / VARCHAR(31); a fresh hex prefix keeps it
        # unique within the (rolled-back) example without exceeding the width.
        account_number = uuid.uuid4().hex[:31]

        async with db_env.engine.connect() as conn:
            trans = await conn.begin()
            try:
                await conn.execute(
                    chart_of_accounts.insert().values(
                        account_number=account_number,
                        account_name="Round Trip",
                        account_type="ASSET",
                        current_balance=value,
                    )
                )
                result = await conn.execute(
                    select(chart_of_accounts.c.current_balance).where(
                        chart_of_accounts.c.account_number == account_number
                    )
                )
                read_back = result.scalar_one()
            finally:
                # Discard the insert so the unique account_number never persists.
                await trans.rollback()

        # Req 4.6: the value is a Python Decimal, never a binary float.
        assert type(read_back) is Decimal, (
            f"Money_Column must read back as Decimal, got {type(read_back)!r}"
        )
        assert not isinstance(read_back, float)
        # Req 4.3 / 4.6: exact value with four fractional digits preserved.
        assert read_back == expected, (
            f"round-trip mismatch: wrote {value} expected {expected} got {read_back}"
        )

    db_env.run(_check())
