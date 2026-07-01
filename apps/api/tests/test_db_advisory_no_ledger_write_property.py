"""DB-backed property test that the copilot never writes ledger tables directly.

# Feature: ai-copilot-dspy, Property 6: The copilot never writes ledger tables directly

**Property:** for any capability execution (``SUGGESTION``, ``RECONCILIATION``,
or ``CHAT``) that produces and persists an advisory output, no row in the three
ledger tables — ``events``, ``chart_of_accounts``, ``projected_ledger_entries``
— is created, updated, or deleted as a *direct effect*, and no
``Authorized_Command_Path`` command is submitted merely by producing the
advisory output:

    ∀ capability ∈ {suggest, propose_reconciliation, chat}, ∀ acting ctx:
        running the capability ...
          * leaves all three ledger tables byte-identical (same row count and
            same content signature — no insert/update/delete);
          * persists exactly one advisory record in the acting tenant's scope
            (ai_suggestions / ai_reconciliation_proposals / ai_chat_turns
            grows by exactly 1); and
          * submits NO command — the gate's commit_fn / override_fn are never
            invoked (producing advisory output is not an action — Req 4.3, 5.2,
            9.1).

The capability is exercised against a **real** :class:`CopilotEngine` wired with
a real :class:`AIRecordStore`, the real resolver-sourced
:func:`~finops_api.copilot.grounding.build_grounding`, a deterministic
network-free ``Mock_LM`` (scripted so the chat capability proposes ``NONE`` — no
real action is even attempted), and a :class:`CommandGate` whose two
``Authorized_Command_Path`` backends are replaced by **spies**. Because the spy
backends record every forwarded call, asserting they were never called proves no
command was submitted as a direct effect of producing advisory output.

To give grounding real content, each tenant schema is seeded once with baseline
rows in all three ledger tables; the property snapshots a count+content
signature of each ledger table immediately before and after every capability
execution and asserts they are unchanged.

The DB fixture mirrors ``test_db_command_gate_scope_routing_property.py`` and
``test_db_ai_record_tenant_isolation_property.py`` exactly: one container for the
module, ``upgrade_global_catalog`` once, a pool of distinct ``STARTUP_POOL``
tenant schemas provisioned via ``upgrade_tenant_template`` (each with a matching
``global_catalog.tenants`` row), and the ``AI_Table_Set`` materialized into each
schema from the shared ``tenant_metadata`` (the spec-1 ``Tenant_Schema_Template``
``MetaData``) via ``schema_translate_map``. This spec authors no migration of its
own; if Docker is unavailable the test skips.

**Validates: Requirements 4.2, 4.3, 5.2, 5.6, 9.1**
"""

from __future__ import annotations

import asyncio
import json
import os
import subprocess
import uuid
from collections.abc import Iterator
from dataclasses import dataclass, field
from decimal import Decimal
from pathlib import Path
from typing import Any
from unittest import mock

import dspy
import pytest
from hypothesis import HealthCheck, given, settings
from hypothesis import strategies as st
from sqlalchemy.ext.asyncio import create_async_engine

from finops_api.auth import TenantContext
from finops_api.copilot.command_gate import CommandGate, OverrideForwardResult
from finops_api.copilot.engine import (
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
from finops_api.db.migration_runner import (
    upgrade_global_catalog,
    upgrade_tenant_template,
)
from finops_api.db.tables import tenant_metadata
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

#: The three ledger tables the copilot must NEVER write directly (Req 9.1).
_LEDGER_TABLES = ("events", "chart_of_accounts", "projected_ledger_entries")

#: Acting scopes deliberately include BOTH command scopes. Producing advisory
#: output must submit no command even when the actor *is* fully authorized — the
#: strongest form of "advisory-only" (Req 4.3, 5.2, 9.1).
_ACTING_SCOPES = ["ledger:write", "invoice:approve", "report:read"]

#: The advisory record table each capability grows by exactly one row.
_ADVISORY_TABLE = {
    "suggest": "ai_suggestions",
    "propose_reconciliation": "ai_reconciliation_proposals",
    "chat": "ai_chat_turns",
}

# A deterministic Mock_LM script. ``GroundingContext.render`` always begins with
# the literal ``"TENANT:"``, and grounding is an input field of every capability
# module's prompt, so keying on the ``"TENANT"`` substring matches every internal
# LM call. The single scripted value carries every output field the three
# capabilities need; crucially ``proposed_action`` is ``"NONE"`` so the chat
# capability proposes no real action and no command is ever attempted.
_SCRIPT: dict[str, dict[str, Any]] = {
    "TENANT": {
        # ChainOfThought (suggestion) — reasoning + declared outputs.
        "reasoning": "deterministic reasoning",
        "suggested_account": "6000-Meals",
        "rationale": "scripted advisory rationale",
        # Predict (reconciliation) — advisory confidence score, never money.
        "match_confidence": "0.5",
        # ReAct (chat) action-selection step — finish immediately.
        "next_thought": "I can answer directly from the grounding.",
        "next_tool_name": "finish",
        "next_tool_args": {},
        # ReAct (chat) answer-extraction step — propose NO real action.
        "answer": "Scripted advisory answer.",
        "proposed_action": "NONE",
    }
}


# ---------------------------------------------------------------------------
# Docker discovery helpers (mirrors test_db_command_gate_scope_routing_property.py)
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

    @property
    def total_calls(self) -> int:
        return len(self.commit_calls) + len(self.override_calls)


# ---------------------------------------------------------------------------
# Module fixture: one container, catalog + a pool of seeded tenants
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


async def _seed_ledger(conn: asyncpg.Connection, schema: str) -> None:
    """Seed baseline rows into the three ledger tables of ``schema``.

    Gives :func:`build_grounding` real content to render. Two accounts, two
    ledger entries posting against them, and two events.
    """
    acct_cash = uuid.uuid4()
    acct_expense = uuid.uuid4()
    await conn.execute(
        f'INSERT INTO "{schema}".chart_of_accounts '
        "(id, account_number, account_name, account_type, current_balance, is_active) "
        "VALUES ($1, '1000', 'Cash', 'ASSET', $2, TRUE)",
        acct_cash,
        Decimal("1500.0000"),
    )
    await conn.execute(
        f'INSERT INTO "{schema}".chart_of_accounts '
        "(id, account_number, account_name, account_type, current_balance, is_active) "
        "VALUES ($1, '6000', 'Meals', 'EXPENSE', $2, TRUE)",
        acct_expense,
        Decimal("300.0000"),
    )

    journal_entry_id = uuid.uuid4()
    for account_id, debit, credit in (
        (acct_expense, Decimal("300.0000"), Decimal("0.0000")),
        (acct_cash, Decimal("0.0000"), Decimal("300.0000")),
    ):
        await conn.execute(
            f'INSERT INTO "{schema}".projected_ledger_entries '
            "(id, source_event_id, journal_entry_id, account_id, debit_amount, "
            "credit_amount, description, posted_at) "
            "VALUES ($1, $2, $3, $4, $5, $6, 'baseline entry', NOW())",
            uuid.uuid4(),
            uuid.uuid4(),
            journal_entry_id,
            account_id,
            debit,
            credit,
        )

    for version, event_type in ((1, "JournalEntryBooked"), (2, "AccountUpdated")):
        await conn.execute(
            f'INSERT INTO "{schema}".events '
            "(event_id, aggregate_type, aggregate_id, version, event_type, data, metadata) "
            "VALUES ($1, 'JournalEntry', $2, $3, $4, $5::jsonb, $6::jsonb)",
            uuid.uuid4(),
            journal_entry_id,
            version,
            event_type,
            json.dumps({"seed": True}),
            json.dumps({"source": "test-seed"}),
        )


@pytest.fixture(scope="module")
def db_env() -> Iterator[_DbEnv]:
    """Start PostgreSQL once, provision + seed a tenant pool, yield env."""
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
                # Seed baseline ledger rows so grounding renders real content.
                await _seed_ledger(conn, t.schema_name)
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
    """Build a fully-scoped ``TenantContext`` for a tenant.

    ``user_id`` is a fresh UUID string so the store's identity derivation (which
    parses it for audit/attribution columns) succeeds.
    """
    return TenantContext(
        user_id=str(uuid.uuid4()),
        tenant_id=str(tenant.tenant_id),
        schema_name=tenant.schema_name,
        scopes=list(_ACTING_SCOPES),
    )


async def _ledger_signature(env: _DbEnv, schema: str) -> dict[str, str]:
    """Return a count+content signature for each ledger table in ``schema``.

    The signature combines the row count with an order-independent md5 of every
    row's full text, so ANY insert, update, or delete changes it.
    """
    signatures: dict[str, str] = {}
    for table in _LEDGER_TABLES:
        value = await env.conn.fetchval(
            "SELECT count(*)::text || '|' || "
            "coalesce(md5(string_agg(row_text, '~' ORDER BY row_text)), '') "
            f'FROM (SELECT (t.*)::text AS row_text FROM "{schema}".{table} t) AS sub'
        )
        signatures[table] = str(value)
    return signatures


async def _advisory_count(env: _DbEnv, schema: str, table: str) -> int:
    """Count rows in an advisory AI table in ``schema``."""
    value = await env.conn.fetchval(f'SELECT count(*) FROM "{schema}".{table}')
    return int(value)


async def _cleanup_advisory(env: _DbEnv, schema: str) -> None:
    """Delete every advisory + audit row in ``schema`` (keep the pool clean)."""
    await env.conn.execute(f'DELETE FROM "{schema}".ai_suggestions')
    await env.conn.execute(f'DELETE FROM "{schema}".ai_reconciliation_proposals')
    # Turns cascade-delete with their session.
    await env.conn.execute(f'DELETE FROM "{schema}".ai_chat_sessions')
    await env.conn.execute(f'DELETE FROM "{schema}".ai_action_audit')


async def _run_capability(
    engine: CopilotEngine,
    capability: str,
    ctx: TenantContext,
    untrusted_text: str,
) -> None:
    """Execute the chosen advisory capability under ``ctx``."""
    if capability == "suggest":
        await engine.suggest(ctx, SuggestionRequest(transaction_text=untrusted_text))
    elif capability == "propose_reconciliation":
        await engine.propose_reconciliation(
            ctx,
            ProposeReconciliationRequest(
                bank_transaction_id=uuid.uuid4(),
                bank_transaction=untrusted_text,
                candidates=[
                    (uuid.uuid4(), "Invoice INV-100"),
                    (uuid.uuid4(), "Journal JE-200"),
                ],
            ),
        )
    else:  # chat
        await engine.chat(ctx, None, untrusted_text)


# ---------------------------------------------------------------------------
# Generators
# ---------------------------------------------------------------------------

_capabilities = st.sampled_from(("suggest", "propose_reconciliation", "chat"))
_tenant_indices = st.integers(min_value=0, max_value=_POOL_SIZE - 1)

# Untrusted free text, including adversarial-looking instructions, treated purely
# as data by the capability modules.
_untrusted_text = st.text(
    alphabet=st.characters(min_codepoint=32, max_codepoint=126),
    min_size=0,
    max_size=80,
)

_HEALTH = [HealthCheck.function_scoped_fixture, HealthCheck.too_slow]


# ---------------------------------------------------------------------------
# Property: producing advisory output writes no ledger table and submits no command
# ---------------------------------------------------------------------------


@settings(max_examples=100, deadline=None, suppress_health_check=_HEALTH)
@given(
    capability=_capabilities,
    tenant_index=_tenant_indices,
    untrusted_text=_untrusted_text,
)
def test_advisory_capabilities_never_write_ledger_or_submit_command(
    db_env: _DbEnv,
    capability: str,
    tenant_index: int,
    untrusted_text: str,
) -> None:
    """Advisory output writes no ledger table and submits no command (Req 4.2, 4.3, 5.2, 5.6, 9.1)."""
    tenant = db_env.tenants[tenant_index]
    ctx = _context_for(tenant)
    advisory_table = _ADVISORY_TABLE[capability]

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

    # Deterministic, network-free Mock_LM scripted so chat proposes NO action.
    build_mock_lm(dict(_SCRIPT))

    async def _check() -> None:
        try:
            ledger_before = await _ledger_signature(db_env, tenant.schema_name)
            advisory_before = await _advisory_count(
                db_env, tenant.schema_name, advisory_table
            )

            # litellm.completion is the only path to a real endpoint; the bound
            # Mock_LM never uses it, so this is a safety net proving the run is
            # network-free while we assert the ledger/command invariants.
            with mock.patch("litellm.completion") as mocked_completion:
                await _run_capability(engine, capability, ctx, untrusted_text)
                assert mocked_completion.call_count == 0

            ledger_after = await _ledger_signature(db_env, tenant.schema_name)
            advisory_after = await _advisory_count(
                db_env, tenant.schema_name, advisory_table
            )

            # 1. The three ledger tables are byte-identical — no insert / update /
            #    delete occurred as a direct effect (Req 4.2, 5.2, 9.1).
            assert ledger_after == ledger_before, (
                "producing advisory output must not change any ledger table; "
                f"before={ledger_before} after={ledger_after}"
            )

            # 2. Exactly one advisory record was persisted in the acting scope.
            assert advisory_after - advisory_before == 1, (
                f"exactly one {advisory_table} row must be persisted; "
                f"before={advisory_before} after={advisory_after}"
            )

            # 3. No command was submitted merely by producing advisory output —
            #    the gate's command-path backends were never invoked (Req 4.3,
            #    5.6, 9.1).
            assert spies.total_calls == 0, (
                "producing advisory output must submit no command; "
                f"commit_calls={spies.commit_calls} override_calls={spies.override_calls}"
            )
        finally:
            await _cleanup_advisory(db_env, tenant.schema_name)

    db_env.run(_check())
