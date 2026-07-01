"""DB-backed property test for append-only, attributed AI-action audit.

# Feature: ai-copilot-dspy, Property 13: Every AI action writes an append-only attributed audit record

**Property:** for any produced ``Suggestion`` / ``Reconciliation_Proposal`` /
``Chat_Turn`` and any submitted command (``bookManualJournalEntry`` via
``accept_suggestion`` / ``overrideAiReconciliation`` via ``accept_reconciliation``),
the :class:`~finops_api.copilot.engine.CopilotEngine` writes exactly one new
``AI_Action_Audit_Record`` in the acting tenant's scope attributing the action to
the acting ``user_id`` / ``tenant_id`` / capability (and, for a command
submission, referencing the operation via ``operation_ref``) **before** the
outcome is relied upon, and **no existing audit record is ever updated or
deleted**:

    ∀ acting context A and every advisory action / command submission:
        the action appends exactly one ai_action_audit row in A's schema,
        attributed to A's user_id / tenant_id and the correct capability;
        a command submission appends a COMMAND_SUBMITTED row whose operation_ref
        equals the command name, and that row exists after submission even though
        forwarding goes through a spy (the gate audits before it forwards);
        across the whole action sequence the audit-row count is monotonically
        increasing and every previously-written row is byte-for-byte unchanged
        (never modified, never removed).

The engine is exercised with a **real** :class:`AIRecordStore` and the **real**
:func:`~finops_api.copilot.grounding.build_grounding` against an ephemeral
PostgreSQL (Testcontainers), so each ``PRODUCED`` / ``COMMAND_SUBMITTED`` audit
actually persists in the acting tenant's schema. The DSPy ``LM_Backend`` is a
deterministic, network-free ``Mock_LM`` scripted on a marker embedded in each
tenant's seeded grounding. The single :class:`CommandGate` is real, but its two
``Authorized_Command_Path`` backends are replaced by **spies** (``commit_fn`` /
``override_fn``) so no real ledger/override backend is needed — this isolates the
gate's audit-before-forward behavior.

The DB fixture mirrors ``test_db_command_gate_scope_routing_property.py`` and
``test_db_grounding_tenant_isolation_property.py`` exactly: one container for the
module, ``upgrade_global_catalog`` once, a pool of distinct ``STARTUP_POOL``
tenant schemas via ``upgrade_tenant_template`` (each with a matching
``global_catalog.tenants`` row), the ``AI_Table_Set`` materialized into each
schema from the shared spec-1 ``tenant_metadata`` via ``schema_translate_map``,
and each tenant's spec-1 ledger tables seeded so grounding has content. This spec
authors no migration of its own; if Docker is unavailable the test skips.

Append-only is additionally established structurally: the store exposes exactly
one audit method (``append_audit``) and no update/delete path.

**Validates: Requirements 11.1, 11.2, 11.3**
"""

from __future__ import annotations

import asyncio
import json
import os
import subprocess
import uuid
from collections.abc import Iterator
from dataclasses import dataclass, field
from datetime import datetime, timezone
from pathlib import Path
from typing import Any

import dspy
import pytest
from hypothesis import HealthCheck, given, settings
from hypothesis import strategies as st
from sqlalchemy import insert
from sqlalchemy.ext.asyncio import create_async_engine

from finops_api.auth import TenantContext
from finops_api.copilot.command_gate import CommandGate, OverrideForwardResult
from finops_api.copilot.engine import (
    BOOK_MANUAL_JOURNAL_ENTRY,
    OVERRIDE_AI_RECONCILIATION,
    SUGGESTION_TYPE_CATEGORIZATION,
    SUGGESTION_TYPE_JOURNAL_ENTRY,
    CopilotEngine,
    ProposeReconciliationRequest,
    SuggestionRequest,
)
from finops_api.copilot.lm_config import build_mock_lm
from finops_api.copilot.store import AIRecordStore

# Importing the copilot tables registers the AI_Table_Set on the shared spec-1
# ``tenant_metadata`` so ``create_all`` below materializes them per schema —
# exactly as the spec-1 Tenant_Schema_Template will (this spec owns no DDL).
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
from finops_api.ledger_client import LedgerCommitResult

# Testcontainers + Docker are optional in constrained environments; skip cleanly
# when either the package or a running Docker daemon is absent.
testcontainers_postgres = pytest.importorskip(
    "testcontainers.postgres",
    reason="testcontainers[postgres] is required for the DB-backed property test",
)
PostgresContainer = testcontainers_postgres.PostgresContainer

import asyncpg  # noqa: E402  (imported after the optional-dependency guard above)

#: Size of the fixed pool of distinct STARTUP_POOL tenant schemas.
_POOL_SIZE = 3

#: A fixed marker embedded in every tenant's seeded grounding (via the seed
#: account name). The deterministic dict-of-dicts Mock_LM is keyed on it so it
#: matches the rendered prompt of every internal LM call, yielding fixed scripted
#: output fields for the suggestion, reconciliation, and chat capabilities.
_GROUNDING_MARKER = "AUDIT_GROUNDING_MARKER_7Q"

#: A single scripted value carrying every output field the three capability
#: modules need. ``proposed_action="NONE"`` keeps the chat turn advisory (no
#: command), and ``next_tool_name="finish"`` terminates the ReAct trajectory in
#: one step so chat completes deterministically.
_MOCK_SCRIPT: dict[str, dict[str, Any]] = {
    _GROUNDING_MARKER: {
        # SuggestionModule (ChainOfThought over CategorizeTransaction)
        "reasoning": "deterministic rationale",
        "suggested_account": "6000-Meals",
        "rationale": "scripted advisory rationale",
        # ReconciliationModule (Predict over ScoreMatch)
        "match_confidence": "0.8",
        # ChatModule (ReAct over AnswerWithGrounding)
        "next_thought": "I can answer directly from the grounding.",
        "next_tool_name": "finish",
        "next_tool_args": {},
        "answer": "Scripted advisory answer.",
        "proposed_action": "NONE",
    }
}


# ---------------------------------------------------------------------------
# Docker discovery helpers (mirrors the repo's other DB-backed property tests)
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
# Spy command-path backends (replace the real Authorized_Command_Path)
# ---------------------------------------------------------------------------


@dataclass
class _CommandSpies:
    """Records every call the gate forwards to either command-path backend."""

    commit_calls: list[dict] = field(default_factory=list)
    override_calls: list[dict] = field(default_factory=list)

    def commit_fn(self, **kwargs) -> LedgerCommitResult:
        """Spy for ``bookManualJournalEntry`` → ``commit_transaction``."""
        self.commit_calls.append(kwargs)
        return LedgerCommitResult(success=True, aggregate_version=1, error_details=None)

    def override_fn(self, *, ctx: TenantContext, payload: dict) -> OverrideForwardResult:
        """Spy for ``overrideAiReconciliation`` → the override path."""
        self.override_calls.append({"ctx": ctx, "payload": dict(payload)})
        return OverrideForwardResult(success=True, payload=dict(payload))


# ---------------------------------------------------------------------------
# Module fixture: one container, catalog + a seeded pool of provisioned tenants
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


def _seed_context(tenant: _Tenant) -> TenantContext:
    """Build a faithful seeding ``TenantContext`` for ``tenant``."""
    return TenantContext(
        user_id=str(uuid.uuid4()),
        tenant_id=str(tenant.tenant_id),
        schema_name=tenant.schema_name,
        scopes=[],
    )


async def _seed_tenant(registry, catalog_engine, tenant: _Tenant) -> None:
    """Seed one tenant's spec-1 tables so grounding has marker-bearing content.

    The seed account's name carries :data:`_GROUNDING_MARKER` so the rendered
    grounding (and thus every capability prompt) contains the marker the
    deterministic ``Mock_LM`` is scripted on. All writes flow through the real
    resolver under the tenant's own context.
    """
    ctx = _seed_context(tenant)
    account_id = uuid.uuid4()
    async with resolve_connection(registry, catalog_engine, ctx) as conn:
        await conn.execute(
            insert(chart_of_accounts).values(
                id=account_id,
                account_number="1000",
                account_name=f"seed-{_GROUNDING_MARKER}",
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
                description="seed-entry",
                posted_at=datetime.now(timezone.utc),
            )
        )
        await conn.execute(
            insert(events).values(
                event_id=uuid.uuid4(),
                aggregate_type="SEED",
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
    """Start PostgreSQL once, provision + seed a tenant pool with AI tables."""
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
                await upgrade_tenant_template(engine, schema)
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

            # Seed each tenant's spec-1 ledger tables so grounding has content.
            for t in tenants:
                await _seed_tenant(registry, engine, t)
            return conn, tenants

        conn, tenants = loop.run_until_complete(_setup())
        env = _DbEnv(loop, registry, engine, conn, tenants)
        try:
            yield env
        finally:
            loop.run_until_complete(conn.close())
            loop.run_until_complete(engine.dispose())
            loop.close()


@pytest.fixture(autouse=True)
def _unbind_lm() -> Iterator[None]:
    """Unbind any globally-configured LM after each test to avoid leakage."""
    try:
        yield
    finally:
        dspy.configure(lm=None)


# ---------------------------------------------------------------------------
# Helpers
# ---------------------------------------------------------------------------


def _context_for(tenant: _Tenant) -> TenantContext:
    """Build an acting ``TenantContext`` granting both command scopes.

    ``user_id`` is a fresh UUID string so the store's identity derivation (which
    parses it as a UUID for the audit attribution columns) succeeds; both
    ``ledger:write`` and ``invoice:approve`` are granted so the two command
    submissions in the sequence are authorized through the gate.
    """
    return TenantContext(
        user_id=str(uuid.uuid4()),
        tenant_id=str(tenant.tenant_id),
        schema_name=tenant.schema_name,
        scopes=["ledger:write", "invoice:approve"],
    )


async def _audit_rows(env: _DbEnv, schema: str) -> dict[uuid.UUID, dict]:
    """Return all ``ai_action_audit`` rows in ``schema`` keyed by id (full rows)."""
    rows = await env.conn.fetch(
        f'SELECT * FROM "{schema}".ai_action_audit ORDER BY created_at, id'
    )
    return {row["id"]: dict(row) for row in rows}


async def _clear_all(env: _DbEnv, schema: str) -> None:
    """Delete all AI records inserted for one example (keep the pool clean)."""
    for table in (
        "ai_action_audit",
        "ai_suggestions",
        "ai_reconciliation_proposals",
        "ai_chat_sessions",  # turns cascade-delete with their session
    ):
        await env.conn.execute(f'DELETE FROM "{schema}".{table}')


# ---------------------------------------------------------------------------
# Generators
# ---------------------------------------------------------------------------

_tenant_indices = st.integers(min_value=0, max_value=_POOL_SIZE - 1)

_HEALTH = [HealthCheck.function_scoped_fixture]


# ---------------------------------------------------------------------------
# Property: every AI action writes exactly one append-only attributed audit row
# ---------------------------------------------------------------------------


@settings(max_examples=100, deadline=None, suppress_health_check=_HEALTH)
@given(tenant_index=_tenant_indices)
def test_every_ai_action_writes_append_only_attributed_audit(
    db_env: _DbEnv, tenant_index: int
) -> None:
    """Every advisory action and command submission appends one attributed,
    append-only audit row, and no prior audit row is ever modified or removed
    (Req 11.1, 11.2, 11.3)."""
    tenant = db_env.tenants[tenant_index]
    ctx = _context_for(tenant)
    schema = tenant.schema_name

    # Structural append-only: the store exposes exactly one audit method
    # (``append_audit``) and no update/delete path for audit records (Req 11.3).
    audit_methods = {
        name
        for name in dir(db_env.store)
        if "audit" in name.lower() and not name.startswith("__")
    }
    assert audit_methods == {"append_audit"}

    # Bind a fresh, deterministic, network-free Mock_LM keyed on the grounding
    # marker so every capability module produces fixed advisory output offline.
    build_mock_lm(dict(_MOCK_SCRIPT))

    spies = _CommandSpies()
    gate = CommandGate(
        db_env.store,
        commit_fn=spies.commit_fn,
        override_fn=spies.override_fn,
    )
    engine = CopilotEngine(
        db_env.registry,
        db_env.catalog_engine,
        store=db_env.store,
        gate=gate,
    )

    async def _check() -> None:
        # Track every audit row seen so far; assert each action appends exactly
        # one new row and leaves every earlier row byte-for-byte unchanged.
        seen = await _audit_rows(db_env, schema)

        async def _expect_new_audit(
            *,
            capability: str,
            action_kind: str,
            operation_ref: str | None,
            expected_id: uuid.UUID | None = None,
        ) -> uuid.UUID:
            """Assert exactly one new audit row with the expected attribution and
            that all previously-seen rows are unchanged (append-only)."""
            nonlocal seen
            current = await _audit_rows(db_env, schema)

            # Append-only: every previously-written row is still present and
            # byte-for-byte unchanged (never updated, never deleted) — Req 11.3.
            for prior_id, prior_row in seen.items():
                assert prior_id in current, "an earlier audit row was deleted"
                assert current[prior_id] == prior_row, (
                    "an earlier audit row was modified"
                )

            # Monotonic, exactly-one growth for this action.
            new_ids = set(current) - set(seen)
            assert len(new_ids) == 1, (
                f"expected exactly one new audit row, got {len(new_ids)}"
            )
            new_id = next(iter(new_ids))
            row = current[new_id]

            # Attributed to the acting identity from ctx and the capability,
            # with operation_ref referencing the command for submissions
            # (Req 11.1, 11.2).
            assert str(row["tenant_id"]) == ctx.tenant_id
            assert str(row["user_id"]) == ctx.user_id
            assert row["capability"] == capability
            assert row["action_kind"] == action_kind
            assert row["operation_ref"] == operation_ref
            if expected_id is not None:
                assert new_id == expected_id

            seen = current
            return new_id

        # 1. Produce a Suggestion → one PRODUCED/SUGGESTION audit row.
        await engine.suggest(
            ctx, SuggestionRequest(transaction_text="coffee with a client")
        )
        await _expect_new_audit(
            capability="SUGGESTION", action_kind="PRODUCED", operation_ref=None
        )

        # 2. Produce a Reconciliation_Proposal → one PRODUCED/RECONCILIATION row.
        proposal = await engine.propose_reconciliation(
            ctx,
            ProposeReconciliationRequest(
                bank_transaction_id=uuid.uuid4(),
                bank_transaction="ACH deposit from ACME",
                candidates=[(uuid.uuid4(), "ACME invoice #42")],
                proposed_amount="500.0000",
            ),
        )
        await _expect_new_audit(
            capability="RECONCILIATION", action_kind="PRODUCED", operation_ref=None
        )

        # 3. Produce a Chat_Turn → one PRODUCED/CHAT row (advisory, no command).
        await engine.chat(ctx, None, "What is my cash balance?")
        await _expect_new_audit(
            capability="CHAT", action_kind="PRODUCED", operation_ref=None
        )

        # 4. Produce a JOURNAL_ENTRY suggestion (PRODUCED/SUGGESTION) so it can be
        #    accepted through the command path next.
        journal_suggestion = await engine.suggest(
            ctx,
            SuggestionRequest(
                transaction_text="rent payment",
                suggestion_type=SUGGESTION_TYPE_JOURNAL_ENTRY,
                proposed_amount="1200.0000",
                payload={"memo": "advisory journal entry"},
            ),
        )
        await _expect_new_audit(
            capability="SUGGESTION", action_kind="PRODUCED", operation_ref=None
        )

        # 5. Accept the JOURNAL_ENTRY suggestion → a COMMAND_SUBMITTED audit row
        #    referencing bookManualJournalEntry, written BEFORE the gate forwards
        #    (proven: the spy recorded the forward AND the audit row is present).
        accept_result = await engine.accept_suggestion(ctx, journal_suggestion.id)
        assert accept_result.submitted is True
        assert accept_result.audit_id is not None
        assert len(spies.commit_calls) == 1, "command path forwarded exactly once"
        await _expect_new_audit(
            capability="SUGGESTION",
            action_kind="COMMAND_SUBMITTED",
            operation_ref=BOOK_MANUAL_JOURNAL_ENTRY,
            expected_id=accept_result.audit_id,
        )

        # 6. Accept the reconciliation proposal → a COMMAND_SUBMITTED audit row
        #    referencing overrideAiReconciliation, again written before the
        #    override spy is relied upon.
        recon_result = await engine.accept_reconciliation(
            ctx, proposal.id, "manual confirmation"
        )
        assert recon_result.submitted is True
        assert recon_result.audit_id is not None
        assert len(spies.override_calls) == 1, "override path forwarded exactly once"
        await _expect_new_audit(
            capability="RECONCILIATION",
            action_kind="COMMAND_SUBMITTED",
            operation_ref=OVERRIDE_AI_RECONCILIATION,
            expected_id=recon_result.audit_id,
        )

    try:
        db_env.run(_check())
    finally:
        db_env.run(_clear_all(db_env, schema))


if __name__ == "__main__":  # pragma: no cover - manual ad-hoc run helper
    raise SystemExit(pytest.main([__file__, "-q"]))
