"""DB-backed property test for tenant-scoped read isolation and faithful mapping.

# Feature: api-graphql-and-realtime, Property 4: Tenant-scoped read isolation and faithful mapping

**Property:** for any two distinct tenants A and B seeded with arbitrary
``chart_of_accounts`` / ``projected_ledger_entries`` rows, a read resolver
invoked for one tenant returns **exactly** that tenant's rows (never the other's)
with each object mapped field-for-field and every monetary field rendered exactly
by :func:`finops_api.graphql.money.format_money`:

    ∀ tenants A ≠ B, ∀ arbitrary rows seeded into A and B:
        resolve_account_balances(..., ctx_A) returns exactly A's accounts
            (id / account_number set == A's, disjoint from B's), each with
            account_id / account_number / account_name mapped verbatim and
            balance == format_money(seeded current_balance); and
        resolve_transaction_ledger(..., ctx_A, big_limit, 0) returns exactly A's
            entries (id set == A's, disjoint from B's) with total_count == A's
            row count and debits / credits == format_money(seeded amounts);
    and symmetrically for B.

Two ``STARTUP_POOL`` tenants (A and B) live in their own schemas inside an
ephemeral PostgreSQL stood up via Testcontainers. Each schema is provisioned with
the full spec-1 tenant template (``upgrade_tenant_template``), which materializes
``chart_of_accounts`` and ``projected_ledger_entries`` (the latter's FK to
``chart_of_accounts.id`` resolves within the same schema), and each gets a
matching ``global_catalog.tenants`` row so ``resolve_connection`` routes a request
for tenant A only into A's schema.

Hypothesis generates the arbitrary per-tenant data sets — account balances and
ledger debit/credit amounts as exact ``NUMERIC(28,4)`` ``Decimal`` values — plus
which tenant is queried. Each example seeds both tenants' fresh rows, runs the
resolver for the chosen tenant, asserts isolation + faithful mapping + exact
``format_money`` rendering, then clears both schemas. This spec authors no DDL of
its own; if Docker is unavailable the test skips cleanly.

**Validates: Requirements 2.2, 2.4, 3.4**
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
from finops_api.db.migration_runner import (
    upgrade_global_catalog,
    upgrade_tenant_template,
)
from finops_api.graphql.money import format_money
from finops_api.graphql.resolvers_read import (
    resolve_account_balances,
    resolve_transaction_ledger,
)

# Testcontainers + Docker are optional in constrained environments; skip cleanly
# when either the package or a running Docker daemon is absent.
testcontainers_postgres = pytest.importorskip(
    "testcontainers.postgres",
    reason="testcontainers[postgres] is required for the DB-backed property test",
)
PostgresContainer = testcontainers_postgres.PostgresContainer

import asyncpg  # noqa: E402  (imported after the optional-dependency guard above)

#: A limit large enough to fetch every seeded ledger entry in one page.
_BIG_LIMIT = 1000

#: A fixed base instant; entry ``posted_at`` values are spread out from here.
_BASE_TIME = datetime(2024, 1, 1, tzinfo=timezone.utc)


# ---------------------------------------------------------------------------
# Docker discovery helpers (mirrors the repo's DB-backed property tests)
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
# Module fixture: one container, catalog + two provisioned tenant schemas
# ---------------------------------------------------------------------------


@dataclass(frozen=True)
class _Tenant:
    """A provisioned STARTUP_POOL tenant: its catalog id, schema, and tag."""

    tenant_id: uuid.UUID
    schema_name: str
    tag: str


class _DbEnv:
    """A reusable event loop + engines + asyncpg conn + the two tenants."""

    def __init__(
        self,
        loop: asyncio.AbstractEventLoop,
        registry: EngineRegistry,
        catalog_engine,
        conn: asyncpg.Connection,
        tenant_a: _Tenant,
        tenant_b: _Tenant,
    ) -> None:
        self.loop = loop
        self.registry = registry
        self.catalog_engine = catalog_engine
        self.conn = conn
        self.tenant_a = tenant_a
        self.tenant_b = tenant_b

    def run(self, coro) -> object:
        """Drive ``coro`` to completion on the persistent loop."""
        return self.loop.run_until_complete(coro)


@pytest.fixture(scope="module")
def db_env() -> Iterator[_DbEnv]:
    """Start PostgreSQL once, provision two tenant schemas, yield the env."""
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

        async def _setup() -> tuple[asyncpg.Connection, _Tenant, _Tenant]:
            await upgrade_global_catalog(engine)

            tenants: list[_Tenant] = []
            for tag in ("A", "B"):
                schema = f"t_{uuid.uuid4().hex}"[:63]
                # Provision the full spec-1 tenant template: this materializes
                # chart_of_accounts and projected_ledger_entries (FK included).
                await upgrade_tenant_template(engine, schema)
                tenants.append(
                    _Tenant(
                        tenant_id=uuid.uuid4(),
                        schema_name=schema,
                        tag=tag,
                    )
                )

            conn = await asyncpg.connect(raw_dsn)
            for t in tenants:
                await conn.execute(
                    "INSERT INTO global_catalog.tenants "
                    "(id, name, target_schema_name) VALUES ($1, $2, $3)",
                    t.tenant_id,
                    f"tenant-{t.tenant_id.hex[:8]}",
                    t.schema_name,
                )
            return conn, tenants[0], tenants[1]

        conn, tenant_a, tenant_b = loop.run_until_complete(_setup())
        env = _DbEnv(loop, registry, engine, conn, tenant_a, tenant_b)
        try:
            yield env
        finally:
            loop.run_until_complete(conn.close())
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
# Seeded-row bookkeeping + seed/clear helpers
# ---------------------------------------------------------------------------


@dataclass(frozen=True)
class _SeededAccount:
    account_id: uuid.UUID
    account_number: str
    account_name: str
    balance: Decimal


@dataclass(frozen=True)
class _SeededEntry:
    entry_id: uuid.UUID
    debit: Decimal
    credit: Decimal


@dataclass(frozen=True)
class _Seeded:
    accounts: tuple[_SeededAccount, ...]
    entries: tuple[_SeededEntry, ...]


async def _seed_tenant(
    conn: asyncpg.Connection,
    tenant: _Tenant,
    accounts: list[tuple[str, Decimal]],
    entries: list[tuple[Decimal, Decimal, int]],
) -> _Seeded:
    """Insert ``accounts``/``entries`` into ``tenant``'s schema; return ids+values.

    Account numbers are tagged with the tenant's tag so A's and B's number sets
    are disjoint; ids are UUIDs and globally unique either way. Each ledger entry
    references one of the tenant's own accounts (FK-valid within the schema).
    """
    schema = tenant.schema_name
    seeded_accounts: list[_SeededAccount] = []
    for i, (name, balance) in enumerate(accounts):
        account_id = uuid.uuid4()
        account_number = f"{tenant.tag}-ACC-{i:04d}"
        await conn.execute(
            f'INSERT INTO "{schema}".chart_of_accounts '
            "(id, account_number, account_name, account_type, current_balance) "
            "VALUES ($1, $2, $3, $4, $5)",
            account_id,
            account_number,
            name,
            "ASSET",
            balance,
        )
        seeded_accounts.append(
            _SeededAccount(account_id, account_number, name, balance)
        )

    seeded_entries: list[_SeededEntry] = []
    for j, (debit, credit, account_index) in enumerate(entries):
        entry_id = uuid.uuid4()
        account_id = seeded_accounts[account_index % len(seeded_accounts)].account_id
        posted_at = _BASE_TIME + timedelta(seconds=j)
        await conn.execute(
            f'INSERT INTO "{schema}".projected_ledger_entries '
            "(id, source_event_id, journal_entry_id, account_id, "
            "debit_amount, credit_amount, description, posted_at) "
            "VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
            entry_id,
            uuid.uuid4(),
            uuid.uuid4(),
            account_id,
            debit,
            credit,
            f"{tenant.tag}-entry-{j}",
            posted_at,
        )
        seeded_entries.append(_SeededEntry(entry_id, debit, credit))

    return _Seeded(tuple(seeded_accounts), tuple(seeded_entries))


async def _clear_tenant(conn: asyncpg.Connection, tenant: _Tenant) -> None:
    """Delete every seeded row in ``tenant``'s schema (FK order: entries first)."""
    schema = tenant.schema_name
    await conn.execute(f'DELETE FROM "{schema}".projected_ledger_entries')
    await conn.execute(f'DELETE FROM "{schema}".chart_of_accounts')


# ---------------------------------------------------------------------------
# Generators
# ---------------------------------------------------------------------------


def _normalize_zero(value: Decimal) -> Decimal:
    """Collapse a signed zero to ``0.0000`` (PostgreSQL stores -0 as 0)."""
    return Decimal("0.0000") if value == 0 else value


# Exact NUMERIC(28,4) decimals: four fractional digits, both signs, wide range,
# with signed zero normalized so the seeded value round-trips unchanged.
_money = st.decimals(
    min_value=Decimal("-1000000000000"),
    max_value=Decimal("1000000000000"),
    places=4,
    allow_nan=False,
    allow_infinity=False,
).map(_normalize_zero)

# Account names / text use a printable ASCII alphabet (no NUL, which PostgreSQL
# text columns reject).
_text = st.text(
    alphabet=st.characters(min_codepoint=32, max_codepoint=126),
    min_size=1,
    max_size=24,
)


@st.composite
def _dataset(draw: st.DrawFn) -> tuple[list[tuple[str, Decimal]], list[tuple[Decimal, Decimal, int]]]:
    """Draw an arbitrary (accounts, entries) data set for one tenant.

    At least one account is always present so ledger entries have a valid FK
    target; entry account indices are bounded by the number of accounts drawn.
    """
    accounts = draw(
        st.lists(st.tuples(_text, _money), min_size=1, max_size=3)
    )
    n_accounts = len(accounts)
    entries = draw(
        st.lists(
            st.tuples(
                _money,
                _money,
                st.integers(min_value=0, max_value=n_accounts - 1),
            ),
            min_size=0,
            max_size=4,
        )
    )
    return accounts, entries


_HEALTH = [HealthCheck.function_scoped_fixture]


# ---------------------------------------------------------------------------
# Property 4: tenant-scoped read isolation + faithful field/money mapping
# ---------------------------------------------------------------------------


@settings(max_examples=100, deadline=None, suppress_health_check=_HEALTH)
@given(
    dataset_a=_dataset(),
    dataset_b=_dataset(),
    query_a=st.booleans(),
)
def test_reads_are_tenant_isolated_and_faithfully_mapped(
    db_env: _DbEnv,
    dataset_a: tuple[list[tuple[str, Decimal]], list[tuple[Decimal, Decimal, int]]],
    dataset_b: tuple[list[tuple[str, Decimal]], list[tuple[Decimal, Decimal, int]]],
    query_a: bool,
) -> None:
    """Reads return exactly the queried tenant's rows, mapped exactly (Req 2.2, 2.4, 3.4).

    **Validates: Requirements 2.2, 2.4, 3.4**
    """
    tenant_a = db_env.tenant_a
    tenant_b = db_env.tenant_b
    accounts_a, entries_a = dataset_a
    accounts_b, entries_b = dataset_b

    async def _check() -> None:
        try:
            seeded_a = await _seed_tenant(db_env.conn, tenant_a, accounts_a, entries_a)
            seeded_b = await _seed_tenant(db_env.conn, tenant_b, accounts_b, entries_b)

            if query_a:
                queried, queried_seeded = tenant_a, seeded_a
                other_seeded = seeded_b
            else:
                queried, queried_seeded = tenant_b, seeded_b
                other_seeded = seeded_a

            ctx = _context_for(queried)

            # --- getAccountBalances ------------------------------------
            balances = await resolve_account_balances(
                db_env.registry, db_env.catalog_engine, ctx
            )

            returned_ids = {b.account_id for b in balances}
            expected_ids = {str(a.account_id) for a in queried_seeded.accounts}
            other_ids = {str(a.account_id) for a in other_seeded.accounts}

            # Isolation: exactly the queried tenant's accounts, never the other's.
            assert returned_ids == expected_ids
            assert returned_ids.isdisjoint(other_ids)

            returned_numbers = {b.account_number for b in balances}
            expected_numbers = {a.account_number for a in queried_seeded.accounts}
            other_numbers = {a.account_number for a in other_seeded.accounts}
            assert returned_numbers == expected_numbers
            assert returned_numbers.isdisjoint(other_numbers)

            # Faithful field-for-field mapping + exact format_money rendering.
            by_id = {str(a.account_id): a for a in queried_seeded.accounts}
            for bal in balances:
                seed = by_id[str(bal.account_id)]
                assert bal.account_name == seed.account_name
                assert bal.balance == format_money(seed.balance)

            # --- getTransactionLedger ----------------------------------
            ledger = await resolve_transaction_ledger(
                db_env.registry, db_env.catalog_engine, ctx, _BIG_LIMIT, 0
            )

            assert ledger.total_count == len(queried_seeded.entries)
            assert len(ledger.entries) == len(queried_seeded.entries)

            returned_entry_ids = {e.id for e in ledger.entries}
            expected_entry_ids = {str(e.entry_id) for e in queried_seeded.entries}
            other_entry_ids = {str(e.entry_id) for e in other_seeded.entries}

            assert returned_entry_ids == expected_entry_ids
            assert returned_entry_ids.isdisjoint(other_entry_ids)

            entry_by_id = {str(e.entry_id): e for e in queried_seeded.entries}
            for entry in ledger.entries:
                seed_entry = entry_by_id[str(entry.id)]
                assert entry.debits == format_money(seed_entry.debit)
                assert entry.credits == format_money(seed_entry.credit)
        finally:
            await _clear_tenant(db_env.conn, tenant_a)
            await _clear_tenant(db_env.conn, tenant_b)

    db_env.run(_check())
