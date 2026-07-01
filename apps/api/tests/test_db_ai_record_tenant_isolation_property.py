"""DB-backed property test for tenant-scoped persistence of AI records.

# Feature: ai-copilot-dspy, Property 5: AI records are persisted to and returned from the acting tenant scope only

**Property:** for any two distinct tenants ``A`` and ``B`` (distinct
``tenant_id`` values bound to distinct ``STARTUP_POOL`` schemas) and any AI
record produced under ``A`` through the :class:`AIRecordStore`, the record is
persisted within ``A``'s schema and is **never** returned to, readable by, or
executable by ``B``:

    ∀ distinct tenants A, B and any AI record kind:
        a record saved through A's store is visible when read through A's store,
        is invisible / not found when read through B's store, and physically
        resides only in A's schema (never B's).

This stands up a **real** PostgreSQL via Testcontainers (one container for the
whole module) following ``test_db_tenant_isolation_property.py`` exactly: it
applies ``upgrade_global_catalog`` once and provisions a small fixed *pool* of
distinct ``STARTUP_POOL`` tenant schemas via ``upgrade_tenant_template``, with a
matching ``global_catalog.tenants`` row per schema (``tier`` defaults to
``STARTUP_POOL``, ``target_schema_name`` equals the schema).

The fixed spec-1 ``tenant_template`` migrations predate the ``AI_Table_Set`` and
do **not** create the AI tables, so — exactly as in
``test_db_ai_money_columns_example.py`` — after provisioning each schema the AI
tables are materialized from the shared ``tenant_metadata`` restricted to
``AI_TABLE_SET`` with ``schema_translate_map={None: schema}``. This models how
the spec-1 ``Tenant_Schema_Template`` (which owns ``tenant_metadata``) creates
them inside each tenant schema; this spec authors no migration of its own.

Hypothesis (≥100 iterations) draws an **ordered pair of distinct tenants** from
the pool and, using the *real* ``AIRecordStore`` (which opens every connection
through ``resolve_connection``), saves one record of each kind under ``A`` then
asserts:

* **Suggestions** — ``read_suggestions(A)`` contains the record; ``read_suggestions(B)`` does not.
* **Reconciliation proposals** — the proposal is readable under ``A`` (via
  ``set_proposal_outcome``) but raises ``KeyError`` under ``B`` (not in scope,
  and the B-scoped statement mutates nothing in A's schema).
* **Automation definitions** — ``read_automation``/``list_automations`` return
  it under ``A`` but ``read_automation(B)`` raises ``KeyError`` and
  ``list_automations(B)`` omits it.
* **Chat sessions/turns** — ``read_session(A)`` returns the persisted turn;
  ``read_session(B)`` raises ``KeyError``.
* **Audit records** — ``append_audit(A)`` lands in ``A``'s schema only and is
  absent from ``B``'s schema (verified by schema-qualified introspection, since
  the append-only audit exposes no read API).

Each example deletes the rows it inserted from the owning schema afterward so no
state accumulates across examples.

Toolchain resilience: if Docker is unavailable the test is skipped rather than
failed, mirroring the repo's existing DB-backed tests.

**Validates: Requirements 3.5, 4.6, 6.5, 7.2, 7.3, 11.4**
"""

from __future__ import annotations

import asyncio
import json
import os
import subprocess
import uuid
from collections.abc import Iterator
from dataclasses import dataclass
from decimal import Decimal
from pathlib import Path

import pytest
from hypothesis import HealthCheck, given, settings
from hypothesis import strategies as st
from sqlalchemy.ext.asyncio import create_async_engine

from finops_api.auth import TenantContext
from finops_api.copilot.models import (
    AIActionAuditRecord,
    AutomationDefinition,
    ChatTurn,
    ReconciliationProposal,
    Suggestion,
)
from finops_api.copilot.store import AIRecordStore

# Importing the copilot tables registers the AI_Table_Set on the shared spec-1
# ``tenant_metadata`` so ``create_all`` below materializes them per schema —
# exactly as the spec-1 Tenant_Schema_Template will (this spec owns no DDL).
from finops_api.copilot.tables import AI_TABLE_SET
from finops_api.db.config import EngineRegistry
from finops_api.db.migration_runner import (
    upgrade_global_catalog,
    upgrade_tenant_template,
)
from finops_api.db.tables import tenant_metadata

# Testcontainers + Docker are optional in constrained environments; skip cleanly
# when either the package or a running Docker daemon is absent.
testcontainers_postgres = pytest.importorskip(
    "testcontainers.postgres",
    reason="testcontainers[postgres] is required for the DB-backed property test",
)
PostgresContainer = testcontainers_postgres.PostgresContainer

import asyncpg  # noqa: E402  (imported after the optional-dependency guard above)

#: Size of the fixed pool of distinct STARTUP_POOL tenant schemas. Drawing an
#: ordered pair of distinct tenants covers many pairings and both orders.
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
# Module fixture: one container, catalog + a pool of provisioned tenants
# ---------------------------------------------------------------------------


@dataclass(frozen=True)
class _Tenant:
    """A provisioned STARTUP_POOL tenant: its catalog id and its own schema."""

    tenant_id: uuid.UUID
    schema_name: str


class _DbEnv:
    """A reusable event loop + engines + connection + provisioned tenant pool."""

    def __init__(
        self,
        loop: asyncio.AbstractEventLoop,
        registry: EngineRegistry,
        catalog_engine,
        conn: asyncpg.Connection,
        tenants: list[_Tenant],
    ) -> None:
        self.loop = loop
        self.registry = registry
        self.catalog_engine = catalog_engine
        self.conn = conn
        self.tenants = tenants
        self.store = AIRecordStore(registry, catalog_engine)

    def run(self, coro) -> object:
        """Drive ``coro`` to completion on the persistent loop."""
        return self.loop.run_until_complete(coro)


@pytest.fixture(scope="module")
def db_env() -> Iterator[_DbEnv]:
    """Start PostgreSQL once, provision a tenant pool with AI tables, yield env.

    A single dedicated event loop owns the migrations, the async engine reused by
    every example's ``resolve_connection`` call, and the asyncpg introspection
    connection. The catalog set is applied once; then ``_POOL_SIZE`` distinct
    tenant schemas are provisioned via ``upgrade_tenant_template`` and a matching
    ``tenants`` row is inserted for each. Because the fixed spec-1 template
    revisions predate the AI tables, the ``AI_Table_Set`` is then materialized
    into each schema from the shared ``tenant_metadata`` (the template's
    ``MetaData``) via ``schema_translate_map={None: schema}``.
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

        # One engine reaches the single container; it backs both catalog lookups
        # and the shared tenant pool (each tenant is isolated by its own schema).
        engine = create_async_engine(async_url)
        registry = EngineRegistry(
            global_catalog_engine=engine,
            tenant_pool_engine=engine,
        )

        async def _create_ai_tables(schema: str) -> None:
            """Materialize the AI_Table_Set into ``schema`` from tenant_metadata."""
            async with engine.connect() as connection:
                connection = await connection.execution_options(
                    schema_translate_map={None: schema}
                )
                await connection.run_sync(
                    lambda sync_conn: tenant_metadata.create_all(
                        sync_conn,
                        tables=list(AI_TABLE_SET),
                        checkfirst=True,
                    )
                )
                await connection.commit()

        async def _setup() -> tuple[asyncpg.Connection, list[_Tenant]]:
            await upgrade_global_catalog(engine)

            tenants: list[_Tenant] = []
            for _ in range(_POOL_SIZE):
                schema = f"t_{uuid.uuid4().hex}"[:63]
                # Fixed spec-1 template revisions (no AI tables yet)...
                await upgrade_tenant_template(engine, schema)
                # ...then the AI_Table_Set, owned by the shared tenant_metadata.
                await _create_ai_tables(schema)
                tenants.append(_Tenant(tenant_id=uuid.uuid4(), schema_name=schema))

            conn = await asyncpg.connect(raw_dsn)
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
            return conn, tenants

        conn, tenants = loop.run_until_complete(_setup())
        env = _DbEnv(loop, registry, engine, conn, tenants)
        try:
            yield env
        finally:
            loop.run_until_complete(conn.close())
            loop.run_until_complete(engine.dispose())
            loop.close()


# ---------------------------------------------------------------------------
# Helpers
# ---------------------------------------------------------------------------


def _context_for(tenant: _Tenant) -> TenantContext:
    """Build a ``TenantContext`` carrying a tenant's id and schema.

    ``user_id`` is a fresh UUID string so the store's identity derivation (which
    parses it as a UUID for audit/attribution columns) succeeds.
    """
    return TenantContext(
        user_id=str(uuid.uuid4()),
        tenant_id=str(tenant.tenant_id),
        schema_name=tenant.schema_name,
        scopes=[],
    )


async def _count_audit_in_schema(env: _DbEnv, schema: str, audit_id: uuid.UUID) -> int:
    """Count ``ai_action_audit`` rows with ``id == audit_id`` in ``schema``."""
    value = await env.conn.fetchval(
        f'SELECT count(*) FROM "{schema}".ai_action_audit WHERE id = $1',
        audit_id,
    )
    return int(value)


async def _cleanup(env: _DbEnv, schema: str, ids: dict[str, uuid.UUID]) -> None:
    """Delete the rows inserted for one example from ``schema`` (keep pool clean)."""
    await env.conn.execute(
        f'DELETE FROM "{schema}".ai_suggestions WHERE id = $1', ids["suggestion"]
    )
    await env.conn.execute(
        f'DELETE FROM "{schema}".ai_reconciliation_proposals WHERE id = $1',
        ids["proposal"],
    )
    # Turns cascade-delete with their session.
    await env.conn.execute(
        f'DELETE FROM "{schema}".ai_chat_sessions WHERE id = $1', ids["session"]
    )
    await env.conn.execute(
        f'DELETE FROM "{schema}".ai_automation_definitions WHERE id = $1',
        ids["automation"],
    )
    await env.conn.execute(
        f'DELETE FROM "{schema}".ai_action_audit WHERE id = $1', ids["audit"]
    )


# ---------------------------------------------------------------------------
# Generators
# ---------------------------------------------------------------------------

# An ordered pair of distinct tenant indices: element 0 owns the records, element
# 1 is the foreign tenant. permutations() guarantees distinctness and covers both
# orders of every pair.
_ordered_distinct_pairs = st.permutations(range(_POOL_SIZE)).map(
    lambda perm: (perm[0], perm[1])
)

_HEALTH = [HealthCheck.function_scoped_fixture]


# ---------------------------------------------------------------------------
# Property: AI records persist to and return from the acting tenant scope only
# ---------------------------------------------------------------------------


@settings(max_examples=100, deadline=None, suppress_health_check=_HEALTH)
@given(pair=_ordered_distinct_pairs)
def test_ai_records_are_tenant_scoped(db_env: _DbEnv, pair: tuple[int, int]) -> None:
    """AI records save into A's scope and never return to/readable by B (Req 3.5, 4.6, 6.5, 7.2, 7.3, 11.4)."""
    owner_idx, foreign_idx = pair
    owner = db_env.tenants[owner_idx]
    foreign = db_env.tenants[foreign_idx]
    assert owner.tenant_id != foreign.tenant_id
    assert owner.schema_name != foreign.schema_name

    store = db_env.store
    ctx_a = _context_for(owner)
    ctx_b = _context_for(foreign)

    session_id = uuid.uuid4()

    async def _check() -> None:
        ids: dict[str, uuid.UUID] = {}
        try:
            # -- Suggestion -------------------------------------------------
            saved_suggestion = await store.save_suggestion(
                ctx_a,
                Suggestion(
                    suggestion_type="CATEGORIZATION",
                    payload={"note": "advisory"},
                    proposed_amount="1200.0000",
                ),
            )
            ids["suggestion"] = saved_suggestion.id

            a_suggestions = await store.read_suggestions(ctx_a)
            assert any(s.id == saved_suggestion.id for s in a_suggestions)
            b_suggestions = await store.read_suggestions(ctx_b)
            assert all(s.id != saved_suggestion.id for s in b_suggestions)

            # -- Reconciliation proposal ------------------------------------
            saved_proposal = await store.save_proposal(
                ctx_a,
                ReconciliationProposal(
                    bank_transaction_id=uuid.uuid4(),
                    matched_system_entity_id=uuid.uuid4(),
                    match_confidence=Decimal("0.9500"),
                    proposed_amount="500.0000",
                ),
            )
            ids["proposal"] = saved_proposal.id

            # Readable/executable under A (set_proposal_outcome reads it back).
            read_a = await store.set_proposal_outcome(
                ctx_a, saved_proposal.id, "ACCEPTED"
            )
            assert read_a.id == saved_proposal.id
            assert read_a.outcome == "ACCEPTED"
            # Not found / not executable under B.
            with pytest.raises(KeyError):
                await store.set_proposal_outcome(
                    ctx_b, saved_proposal.id, "ACCEPTED"
                )

            # -- Automation definition --------------------------------------
            saved_def = await store.save_automation(
                ctx_a,
                AutomationDefinition(
                    name="auto",
                    trigger={"kind": "schedule"},
                    steps=[{"module": "SuggestionModule"}],
                    action={"name": "bookManualJournalEntry"},
                    required_scope="ledger:write",
                ),
            )
            ids["automation"] = saved_def.id

            read_def_a = await store.read_automation(ctx_a, saved_def.id)
            assert read_def_a.trigger == saved_def.trigger
            assert read_def_a.steps == saved_def.steps
            assert read_def_a.action == saved_def.action
            a_defs = await store.list_automations(ctx_a)
            assert any(d.id == saved_def.id for d in a_defs)

            with pytest.raises(KeyError):
                await store.read_automation(ctx_b, saved_def.id)
            b_defs = await store.list_automations(ctx_b)
            assert all(d.id != saved_def.id for d in b_defs)

            # -- Chat session / turn ----------------------------------------
            ids["session"] = session_id
            await store.save_chat_turn(
                ctx_a,
                session_id,
                ChatTurn(turn_index=0, user_message="hi", assistant_answer="hello"),
            )
            session_a = await store.read_session(ctx_a, session_id)
            assert session_a.id == session_id
            assert len(session_a.turns) == 1
            assert session_a.turns[0].turn_index == 0
            with pytest.raises(KeyError):
                await store.read_session(ctx_b, session_id)

            # -- Append-only audit (no read API: verify physical placement) -
            saved_audit = await store.append_audit(
                ctx_a,
                AIActionAuditRecord(capability="SUGGESTION", action_kind="PRODUCED"),
            )
            ids["audit"] = saved_audit.id
            assert (
                await _count_audit_in_schema(db_env, owner.schema_name, saved_audit.id)
                == 1
            )
            assert (
                await _count_audit_in_schema(
                    db_env, foreign.schema_name, saved_audit.id
                )
                == 0
            )
        finally:
            if ids:
                await _cleanup(db_env, owner.schema_name, ids)

    db_env.run(_check())
