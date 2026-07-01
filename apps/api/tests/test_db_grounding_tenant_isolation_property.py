"""DB-backed property test for resolver-sourced, tenant-isolated AI reads.

# Feature: ai-copilot-dspy, Property 4: Grounding and AI-table access are tenant-isolated and resolver-sourced

**Property:** for any ``TenantContext``, every grounding read (via
:func:`~finops_api.copilot.grounding.build_grounding`) and every ``AI_Table_Set``
access (via :class:`~finops_api.copilot.store.AIRecordStore`) goes through the
spec-1 ``Connection_Resolver`` and resolves within that tenant's schema **only**,
returning no row resolved for any other tenant — **regardless of any extra
client-supplied field beyond the validated context**. The resolver routes solely
by the stored catalog tenant row keyed on ``ctx.tenant_id`` (see
``resolve_connection``); ``ctx.schema_name`` and any additional attributes a
client might attach are never consulted for routing.

    ∀ acting tenant A (drawn from the pool) and any foreign tenant B:
        build_grounding(A) contains only A's seeded accounts/ledger/events and
        none of B's; AIRecordStore.read_suggestions(A) returns only A's
        suggestion and never B's — and this holds even when the acting context
        carries B's ``schema_name`` and extra injected ``client_supplied_*``
        fields, because routing derives solely from A's catalog tenant row.

This stands up a **real** PostgreSQL via Testcontainers (one container for the
whole module), mirroring ``test_db_tenant_isolation_property.py`` exactly:

* ``upgrade_global_catalog`` is applied once;
* a fixed pool of ``_POOL_SIZE`` distinct ``STARTUP_POOL`` tenant schemas is
  provisioned via ``upgrade_tenant_template`` with a matching
  ``global_catalog.tenants`` row per schema;
* because the fixed spec-1 template revisions predate the AI tables, the
  ``AI_Table_Set`` is materialized into each schema from the shared
  ``tenant_metadata`` via ``create_all(..., tables=list(AI_TABLE_SET))`` under a
  ``schema_translate_map={None: schema}`` engine (the pattern from
  ``test_db_ai_money_columns_example.py``);
* each tenant's spec-1 tables (``chart_of_accounts``, ``projected_ledger_entries``,
  ``events``) are seeded once with a few tenant-distinguishable rows, and one
  tenant-distinguishable AI suggestion is persisted via ``AIRecordStore``.

All per-example work is **read-only** (grounding reads + suggestion reads), so no
state accumulates across Hypothesis examples and the seeded ``events`` rows are
never re-inserted (the event log is append-only).

Toolchain resilience: if Docker is unavailable the test is skipped rather than
failed, mirroring the repo's existing DB-backed tests.

**Validates: Requirements 3.1, 3.2, 3.3, 3.4, 4.1, 5.1, 6.1, 6.2, 8.6, 13.2**
"""

from __future__ import annotations

import asyncio
import json
import os
import subprocess
import uuid
from collections.abc import Iterator
from dataclasses import dataclass
from datetime import datetime, timezone
from pathlib import Path

import pytest
from hypothesis import HealthCheck, given, settings
from hypothesis import strategies as st
from sqlalchemy import insert
from sqlalchemy.ext.asyncio import create_async_engine

from finops_api.auth import TenantContext
from finops_api.copilot.grounding import build_grounding
from finops_api.copilot.models import Suggestion
from finops_api.copilot.store import AIRecordStore
from finops_api.copilot.tables import AI_TABLE_SET
from finops_api.db.config import EngineRegistry
from finops_api.db.connection_resolver import resolve_connection
from finops_api.db.migration_runner import (
    upgrade_global_catalog,
    upgrade_tenant_template,
)
from finops_api.db.tables import (
    chart_of_accounts,
    events,
    projected_ledger_entries,
    tenant_metadata,
)

# Testcontainers + Docker are optional in constrained environments; skip cleanly
# when either the package or a running Docker daemon is absent.
testcontainers_postgres = pytest.importorskip(
    "testcontainers.postgres",
    reason="testcontainers[postgres] is required for the DB-backed property test",
)
PostgresContainer = testcontainers_postgres.PostgresContainer

import asyncpg  # noqa: E402  (imported after the optional-dependency guard above)

#: Size of the fixed pool of distinct STARTUP_POOL tenant schemas. Drawing an
#: ordered pair of distinct tenants from this pool covers many acting/foreign
#: pairings while keeping provisioning a one-time cost.
_POOL_SIZE = 5


# ---------------------------------------------------------------------------
# Docker discovery helpers (mirrors test_db_tenant_isolation_property.py)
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
# Adversarial context: extra client-supplied fields the resolver must ignore
# ---------------------------------------------------------------------------


@dataclass(frozen=True)
class _AdversarialContext(TenantContext):
    """A ``TenantContext`` carrying *extra* client-supplied fields.

    These ``client_supplied_*`` attributes (and a hijacked inherited
    ``schema_name``) model an adversary attaching fields beyond the validated
    context in an attempt to steer reads at another tenant's schema. The
    ``Connection_Resolver`` derives the target solely from the stored catalog
    row keyed on ``tenant_id``, so none of these fields can influence routing.
    """

    client_supplied_schema: str | None = None
    client_supplied_tenant_id: str | None = None
    client_supplied_scope: str | None = None


# ---------------------------------------------------------------------------
# Module fixture: one container, catalog + a seeded pool of provisioned tenants
# ---------------------------------------------------------------------------


@dataclass(frozen=True)
class _Tenant:
    """A provisioned STARTUP_POOL tenant with its distinguishable seed markers."""

    tenant_id: uuid.UUID
    user_id: uuid.UUID
    schema_name: str
    account_marker: str
    ledger_marker: str
    event_marker: str
    suggestion_marker: str

    @property
    def markers(self) -> tuple[str, ...]:
        """All seed markers identifying rows that belong to this tenant."""
        return (
            self.account_marker,
            self.ledger_marker,
            self.event_marker,
            self.suggestion_marker,
        )


class _DbEnv:
    """A reusable event loop + engines + registry + provisioned tenant pool."""

    def __init__(
        self,
        loop: asyncio.AbstractEventLoop,
        registry: EngineRegistry,
        catalog_engine,
        store: AIRecordStore,
        tenants: list[_Tenant],
    ) -> None:
        self.loop = loop
        self.registry = registry
        self.catalog_engine = catalog_engine
        self.store = store
        self.tenants = tenants

    def run(self, coro) -> object:
        """Drive ``coro`` to completion on the persistent loop."""
        return self.loop.run_until_complete(coro)


def _honest_context(tenant: _Tenant) -> TenantContext:
    """Build a faithful ``TenantContext`` for ``tenant``."""
    return TenantContext(
        user_id=str(tenant.user_id),
        tenant_id=str(tenant.tenant_id),
        schema_name=tenant.schema_name,
        scopes=[],
    )


async def _seed_tenant(env_registry, catalog_engine, tenant: _Tenant) -> None:
    """Seed one tenant's spec-1 tables with tenant-distinguishable rows.

    All writes flow through the *real* resolver under the tenant's honest
    context, so the ``schema_translate_map`` routes them into the tenant's own
    schema via the unqualified template table names.
    """
    ctx = _honest_context(tenant)
    account_id = uuid.uuid4()
    async with resolve_connection(env_registry, catalog_engine, ctx) as conn:
        await conn.execute(
            insert(chart_of_accounts).values(
                id=account_id,
                account_number=tenant.account_marker,
                account_name="seed-account",
                account_type="ASSET",
            )
        )
        await conn.execute(
            insert(projected_ledger_entries).values(
                id=uuid.uuid4(),
                source_event_id=uuid.uuid4(),
                journal_entry_id=uuid.uuid4(),
                account_id=account_id,
                debit_amount="100.0000",
                credit_amount="0.0000",
                description=tenant.ledger_marker,
                posted_at=datetime.now(timezone.utc),
            )
        )
        await conn.execute(
            insert(events).values(
                event_id=uuid.uuid4(),
                aggregate_type=tenant.event_marker,
                aggregate_id=uuid.uuid4(),
                version=1,
                event_type="SEED",
                data={},
                metadata={},
            )
        )
        await conn.commit()


@pytest.fixture(scope="module")
def db_env() -> Iterator[_DbEnv]:
    """Start PostgreSQL once, provision + seed a tenant pool, yield the env.

    A single dedicated event loop owns the migrations, the async engines reused
    by every example's ``resolve_connection`` call, and all seeding. The catalog
    set is applied once; then ``_POOL_SIZE`` distinct tenant schemas are
    provisioned via ``upgrade_tenant_template`` with a matching ``tenants`` row
    each. Because the fixed spec-1 template revisions predate the AI tables, the
    ``AI_Table_Set`` is materialized into each schema from the shared
    ``tenant_metadata``. Each tenant is then seeded with tenant-distinguishable
    spec-1 rows and one AI suggestion.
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

        # One engine reaches the single container; it backs both the catalog
        # lookups and the shared tenant pool (each tenant is isolated by its own
        # schema). Reusing one engine across examples is exactly the shared
        # state the isolation property must hold under.
        engine = create_async_engine(async_url)
        registry = EngineRegistry(
            global_catalog_engine=engine,
            tenant_pool_engine=engine,
        )
        store = AIRecordStore(registry, engine)

        async def _setup() -> list[_Tenant]:
            await upgrade_global_catalog(engine)

            tenants: list[_Tenant] = []
            for index in range(_POOL_SIZE):
                schema = f"t_{uuid.uuid4().hex}"[:63]
                await upgrade_tenant_template(engine, schema)

                # Materialize the AI tables into this schema from the shared
                # tenant_metadata (the fixed template revisions do not create
                # them). schema_translate_map routes the unqualified names in.
                schema_engine = create_async_engine(
                    async_url,
                    execution_options={"schema_translate_map": {None: schema}},
                )
                try:
                    async with schema_engine.begin() as connection:
                        await connection.run_sync(
                            lambda sync_conn: tenant_metadata.create_all(
                                sync_conn,
                                tables=list(AI_TABLE_SET),
                                checkfirst=True,
                            )
                        )
                finally:
                    await schema_engine.dispose()

                token = uuid.uuid4().hex[:8]
                tenants.append(
                    _Tenant(
                        tenant_id=uuid.uuid4(),
                        user_id=uuid.uuid4(),
                        schema_name=schema,
                        account_marker=f"acc_{index}_{token}"[:31],
                        ledger_marker=f"ledger-marker-{index}-{token}",
                        event_marker=f"evt_{index}_{token}"[:63],
                        suggestion_marker=f"sug-marker-{index}-{token}",
                    )
                )

            # Insert a catalog row per provisioned tenant (tier defaults to
            # STARTUP_POOL; db_connection_string stays NULL for pool routing).
            conn = await asyncpg.connect(raw_dsn)
            try:
                for t in tenants:
                    await conn.execute(
                        """
                        INSERT INTO global_catalog.tenants
                            (id, name, target_schema_name)
                        VALUES ($1, $2, $3)
                        """,
                        t.tenant_id,
                        f"tenant-{t.tenant_id.hex[:8]}",
                        t.schema_name,
                    )
            finally:
                await conn.close()

            # Seed each tenant's spec-1 tables + one AI suggestion through the
            # real resolver under the tenant's honest context.
            for t in tenants:
                await _seed_tenant(registry, engine, t)
                await store.save_suggestion(
                    _honest_context(t),
                    Suggestion(
                        suggestion_type="CATEGORIZATION",
                        payload={"marker": t.suggestion_marker},
                        proposed_amount=None,
                    ),
                )
            return tenants

        tenants = loop.run_until_complete(_setup())
        env = _DbEnv(loop, registry, engine, store, tenants)
        try:
            yield env
        finally:
            loop.run_until_complete(engine.dispose())
            loop.close()


# ---------------------------------------------------------------------------
# Generators
# ---------------------------------------------------------------------------

# An ordered pair of distinct tenant indices: element 0 is the acting tenant,
# element 1 is a foreign tenant whose schema/id is injected adversarially.
_ordered_distinct_pairs = st.permutations(range(_POOL_SIZE)).map(
    lambda perm: (perm[0], perm[1])
)

_HEALTH = [HealthCheck.function_scoped_fixture]


# ---------------------------------------------------------------------------
# Property: grounding + AI reads are resolver-sourced and tenant-isolated, even
# under adversarial extra client-supplied fields.
# ---------------------------------------------------------------------------


@settings(max_examples=100, deadline=None, suppress_health_check=_HEALTH)
@given(pair=_ordered_distinct_pairs)
def test_grounding_and_ai_access_are_tenant_isolated(
    db_env: _DbEnv, pair: tuple[int, int]
) -> None:
    """Grounding and AI-table reads resolve to the acting tenant's schema only.

    Holds for the honest context and for an adversarial context that injects the
    foreign tenant's ``schema_name`` plus extra ``client_supplied_*`` fields,
    proving the resolver routes solely by the catalog tenant row
    (Req 3.1-3.4, 4.1, 5.1, 6.1, 6.2, 8.6, 13.2).
    """
    acting_idx, foreign_idx = pair
    acting = db_env.tenants[acting_idx]
    foreign = db_env.tenants[foreign_idx]
    assert acting.tenant_id != foreign.tenant_id
    assert acting.schema_name != foreign.schema_name

    foreign_markers = set(foreign.markers)

    # The honest context and an adversarial context for the SAME acting tenant.
    # The adversarial one hijacks schema_name to the foreign schema and attaches
    # extra client-supplied fields the resolver must ignore.
    honest = _honest_context(acting)
    adversarial = _AdversarialContext(
        user_id=str(acting.user_id),
        tenant_id=str(acting.tenant_id),
        schema_name=foreign.schema_name,  # hijacked — must be ignored
        scopes=["ledger:write", "invoice:approve", "admin"],
        client_supplied_schema=foreign.schema_name,
        client_supplied_tenant_id=str(foreign.tenant_id),
        client_supplied_scope="admin",
    )

    async def _check() -> None:
        for ctx in (honest, adversarial):
            # --- Grounding reads route to the acting tenant's schema only ----
            grounding = await build_grounding(
                db_env.registry, db_env.catalog_engine, ctx
            )
            rendered = grounding.render()

            # The acting tenant's seeded content is present.
            assert any(
                a.account_number == acting.account_marker
                for a in grounding.accounts
            ), "acting tenant's account must be visible in its own grounding"
            assert acting.account_marker in rendered
            assert acting.ledger_marker in rendered
            assert acting.event_marker in rendered

            # No foreign tenant's content appears anywhere in the grounding.
            account_numbers = {a.account_number for a in grounding.accounts}
            assert foreign.account_marker not in account_numbers
            for marker in foreign_markers:
                assert marker not in rendered, (
                    f"foreign marker {marker!r} leaked into grounding for "
                    f"tenant {acting.tenant_id}"
                )

            # --- AI_Table_Set reads route to the acting tenant's scope only --
            suggestions = await db_env.store.read_suggestions(ctx)
            seen_markers = {s.payload.get("marker") for s in suggestions}
            assert acting.suggestion_marker in seen_markers, (
                "acting tenant's suggestion must be returned from its own scope"
            )
            assert foreign.suggestion_marker not in seen_markers, (
                f"foreign suggestion {foreign.suggestion_marker!r} leaked into "
                f"tenant {acting.tenant_id}'s AI-table read"
            )

    db_env.run(_check())
