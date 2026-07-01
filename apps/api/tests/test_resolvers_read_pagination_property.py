"""DB-backed property test for ledger pagination correctness and stability.

# Feature: api-graphql-and-realtime, Property 6: Pagination correctness and stability

**Property:** for any set of ``projected_ledger_entries`` rows seeded for a tenant
and any non-negative ``(limit, offset)``,
:func:`finops_api.graphql.resolvers_read.resolve_transaction_ledger` returns a
:class:`~finops_api.graphql_schema.LedgerResult` whose

* ``total_count`` equals the tenant's full row count ``N`` — regardless of the
  ``limit``/``offset`` window (Requirement 3.2); and
* ``entries`` equals positions ``[offset, offset + limit)`` of the rows ordered by
  the resolver's stable ``ORDER BY (posted_at, id)`` (empty when
  ``offset >= total_count``), with every monetary field rendered exactly by
  :func:`~finops_api.graphql.money.format_money` (Requirement 3.6); and

two invocations with identical ``(limit, offset)`` over an unchanged data set
return identical pages — same ordered ids and same rendered amounts
(Requirement 3.5):

    ∀ (limit ≥ 0, offset ≥ 0):
        result.total_count == N
        result.entries == expected_ordered[offset : offset + limit]
        resolve(...) twice == identical page

The expected ordering is computed independently in Python by sorting the seeded
rows by ``(posted_at, id)`` ascending — matching the resolver's ``ORDER BY``.
Several rows deliberately *share* a ``posted_at`` timestamp so the ``id``
tie-breaker governs the stable order (and Python's ``uuid.UUID`` ordering matches
PostgreSQL's byte-wise ``uuid`` comparison, so both agree on the tie-break).

The DB fixture mirrors the repo's established DB-backed pattern
(``test_document_vault_cross_tenant_property.py``): one container for the module,
``upgrade_global_catalog`` once, a single ``STARTUP_POOL`` tenant schema with a
matching ``global_catalog.tenants`` row, and the ``chart_of_accounts`` /
``projected_ledger_entries`` template tables materialized into that schema from
the shared ``tenant_metadata`` via ``schema_translate_map`` (this spec authors no
DDL). ``(limit, offset)`` is driven by Hypothesis over the seeded-once data. If
Docker is unavailable the test skips cleanly.

**Validates: Requirements 3.2, 3.5, 3.6**
"""

from __future__ import annotations

import asyncio
import json
import os
import subprocess
import uuid
from collections.abc import Iterator
from dataclasses import dataclass
from datetime import datetime, timedelta, timezone
from decimal import Decimal
from pathlib import Path

import pytest
from hypothesis import HealthCheck, given, settings
from hypothesis import strategies as st
from sqlalchemy.ext.asyncio import create_async_engine

from finops_api.auth import TenantContext
from finops_api.db.config import EngineRegistry
from finops_api.db.migration_runner import upgrade_global_catalog
from finops_api.db.tables import (
    chart_of_accounts,
    projected_ledger_entries,
    tenant_metadata,
)
from finops_api.graphql.money import format_money
from finops_api.graphql.resolvers_read import resolve_transaction_ledger

# Testcontainers + Docker are optional in constrained environments; skip cleanly
# when either the package or a running Docker daemon is absent.
testcontainers_postgres = pytest.importorskip(
    "testcontainers.postgres",
    reason="testcontainers[postgres] is required for the DB-backed property test",
)
PostgresContainer = testcontainers_postgres.PostgresContainer

import asyncpg  # noqa: E402  (imported after the optional-dependency guard above)

#: Number of ledger rows seeded for the tenant.
_N_ENTRIES = 12

#: Number of chart-of-accounts parent rows (the ledger FK target).
_N_ACCOUNTS = 3


# ---------------------------------------------------------------------------
# Docker discovery helpers (mirrors test_document_vault_cross_tenant_property.py)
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
# Seeded data model
# ---------------------------------------------------------------------------


@dataclass(frozen=True)
class _Entry:
    """One seeded ``projected_ledger_entries`` row plus its expected rendering."""

    id: uuid.UUID
    posted_at: datetime
    description: str
    debit_amount: Decimal
    credit_amount: Decimal


@dataclass(frozen=True)
class _Tenant:
    """A provisioned STARTUP_POOL tenant and its expected-ordered ledger."""

    tenant_id: uuid.UUID
    schema_name: str
    expected_ordered: tuple[_Entry, ...]


class _DbEnv:
    """A reusable event loop + engines + the seeded tenant."""

    def __init__(
        self,
        loop: asyncio.AbstractEventLoop,
        registry: EngineRegistry,
        catalog_engine,
        tenant: _Tenant,
    ) -> None:
        self.loop = loop
        self.registry = registry
        self.catalog_engine = catalog_engine
        self.tenant = tenant

    def run(self, coro) -> object:
        """Drive ``coro`` to completion on the persistent loop."""
        return self.loop.run_until_complete(coro)


def _build_entries() -> list[_Entry]:
    """Build ``_N_ENTRIES`` rows, several sharing a ``posted_at`` timestamp.

    Distinct random ids guarantee the ``(posted_at, id)`` tie-break is exercised
    whenever timestamps collide; amounts span both signs and four-decimal
    precision so ``format_money`` rendering is meaningfully checked.
    """
    base = datetime(2026, 1, 1, 9, 0, 0, tzinfo=timezone.utc)
    # Five distinct timestamps spread across twelve rows force collisions, so the
    # ``id`` tie-breaker decides the stable order for the duplicated buckets.
    minute_slots = [0, 0, 0, 5, 5, 10, 10, 10, 15, 20, 20, 25]
    entries: list[_Entry] = []
    for i in range(_N_ENTRIES):
        posted_at = base + timedelta(minutes=minute_slots[i])
        debit = Decimal(f"{(i + 1) * 100}.{i:02d}10")
        credit = Decimal(f"-{(i + 3) * 50}.{(i * 7) % 100:02d}00")
        entries.append(
            _Entry(
                id=uuid.uuid4(),
                posted_at=posted_at,
                description=f"entry-{i}",
                debit_amount=debit,
                credit_amount=credit,
            )
        )
    return entries


@pytest.fixture(scope="module")
def db_env() -> Iterator[_DbEnv]:
    """Start PostgreSQL once, seed one tenant ledger, yield the env."""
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

        engine = create_async_engine(async_url)
        registry = EngineRegistry(
            global_catalog_engine=engine,
            tenant_pool_engine=engine,
        )

        async def _create_tenant_tables(schema: str) -> None:
            """Materialize the ledger template tables into ``schema`` (no DDL here)."""
            async with engine.connect() as connection:
                connection = await connection.execution_options(
                    schema_translate_map={None: schema}
                )
                await connection.run_sync(
                    lambda sync_conn: tenant_metadata.create_all(
                        sync_conn,
                        tables=[chart_of_accounts, projected_ledger_entries],
                        checkfirst=True,
                    )
                )
                await connection.commit()

        async def _setup() -> _Tenant:
            await upgrade_global_catalog(engine)

            schema = f"t_{uuid.uuid4().hex}"[:63]
            entries = _build_entries()

            conn = await asyncpg.connect(raw_dsn)
            try:
                await conn.execute(f'CREATE SCHEMA "{schema}"')
                await _create_tenant_tables(schema)

                # Parent chart_of_accounts rows (the ledger account_id FK target).
                account_ids = [uuid.uuid4() for _ in range(_N_ACCOUNTS)]
                for j, account_id in enumerate(account_ids):
                    await conn.execute(
                        f'INSERT INTO "{schema}".chart_of_accounts '
                        "(id, account_number, account_name, account_type, "
                        "current_balance) VALUES ($1, $2, $3, $4, $5)",
                        account_id,
                        f"{1000 + j}",
                        f"Account {j}",
                        "ASSET",
                        Decimal("0.0000"),
                    )

                # The ledger rows themselves.
                for k, entry in enumerate(entries):
                    await conn.execute(
                        f'INSERT INTO "{schema}".projected_ledger_entries '
                        "(id, source_event_id, journal_entry_id, account_id, "
                        "debit_amount, credit_amount, description, posted_at) "
                        "VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
                        entry.id,
                        uuid.uuid4(),
                        uuid.uuid4(),
                        account_ids[k % _N_ACCOUNTS],
                        entry.debit_amount,
                        entry.credit_amount,
                        entry.description,
                        entry.posted_at,
                    )

                tenant_id = uuid.uuid4()
                await conn.execute(
                    "INSERT INTO global_catalog.tenants "
                    "(id, name, target_schema_name) VALUES ($1, $2, $3)",
                    tenant_id,
                    f"tenant-{tenant_id.hex[:8]}",
                    schema,
                )
            finally:
                await conn.close()

            # Independent expected ordering: sort by (posted_at, id) ascending —
            # exactly the resolver's ORDER BY. uuid.UUID ordering matches the
            # PostgreSQL byte-wise uuid comparison, so the tie-break agrees.
            expected_ordered = tuple(
                sorted(entries, key=lambda e: (e.posted_at, e.id))
            )
            return _Tenant(
                tenant_id=tenant_id,
                schema_name=schema,
                expected_ordered=expected_ordered,
            )

        tenant = loop.run_until_complete(_setup())
        env = _DbEnv(loop, registry, engine, tenant)
        try:
            yield env
        finally:
            loop.run_until_complete(engine.dispose())
            loop.close()


def _context_for(tenant: _Tenant) -> TenantContext:
    """Build an authorized ``TenantContext`` for ``tenant`` (ledger:read scope)."""
    return TenantContext(
        user_id=str(uuid.uuid4()),
        tenant_id=str(tenant.tenant_id),
        schema_name=tenant.schema_name,
        scopes=["ledger:read"],
    )


# ---------------------------------------------------------------------------
# Property 6: pagination correctness and stability
# ---------------------------------------------------------------------------

_HEALTH = [HealthCheck.function_scoped_fixture]


@settings(max_examples=120, deadline=None, suppress_health_check=_HEALTH)
@given(
    limit=st.integers(min_value=0, max_value=_N_ENTRIES + 5),
    offset=st.integers(min_value=0, max_value=_N_ENTRIES + 5),
)
def test_pagination_correctness_and_stability(
    db_env: _DbEnv,
    limit: int,
    offset: int,
) -> None:
    """total_count is N, the page is the correct slice, and pages are stable.

    **Validates: Requirements 3.2, 3.5, 3.6**
    """
    tenant = db_env.tenant
    ctx = _context_for(tenant)
    expected_ordered = tenant.expected_ordered
    n = len(expected_ordered)

    expected_slice = expected_ordered[offset : offset + limit]

    async def _check() -> None:
        result = await resolve_transaction_ledger(
            db_env.registry,
            db_env.catalog_engine,
            ctx,
            limit,
            offset,
        )

        # total_count is the tenant's full row count regardless of the window
        # (Req 3.2).
        assert result.total_count == n

        # The page equals positions [offset, offset + limit) of the ordered
        # result; empty when offset >= total_count (Req 3.6).
        assert len(result.entries) == len(expected_slice)
        actual_ids = [str(e.id) for e in result.entries]
        expected_ids = [str(e.id) for e in expected_slice]
        assert actual_ids == expected_ids

        # Every monetary field is rendered exactly by format_money, and the
        # scalar fields map faithfully (Req 3.6).
        for actual, expected in zip(result.entries, expected_slice):
            assert actual.debits == format_money(expected.debit_amount)
            assert actual.credits == format_money(expected.credit_amount)
            assert actual.posted_at == expected.posted_at.isoformat()
            assert actual.description == expected.description

        # Stability: a second identical invocation over the unchanged data set
        # returns an identical page — same ordered ids and amounts (Req 3.5).
        result_again = await resolve_transaction_ledger(
            db_env.registry,
            db_env.catalog_engine,
            ctx,
            limit,
            offset,
        )
        assert result_again.total_count == result.total_count
        assert [str(e.id) for e in result_again.entries] == actual_ids
        assert [e.debits for e in result_again.entries] == [
            e.debits for e in result.entries
        ]
        assert [e.credits for e in result_again.entries] == [
            e.credits for e in result.entries
        ]

    db_env.run(_check())
