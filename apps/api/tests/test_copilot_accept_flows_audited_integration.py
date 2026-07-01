"""INTEGRATION test for the copilot's audited accept flows (spec 5, task 10.9).

**INTEGRATION:** ``accept_suggestion`` → ``bookManualJournalEntry`` and
``accept_reconciliation`` → ``overrideAiReconciliation`` exercised against the
**real command path** (a real :class:`~finops_api.copilot.engine.CopilotEngine`,
a real :class:`~finops_api.copilot.store.AIRecordStore`, and a real
:class:`~finops_api.copilot.command_gate.CommandGate`) over an ephemeral
PostgreSQL, asserting that **each accept produces a single audited submission
under the acting context**.

What is real vs. stubbed
------------------------
This is "the real command path with a stubbed ledger": the gate's
scope-check → audit → forward routing runs for real, and only the *ledger
backend* is stubbed. The gate's ``commit_fn`` (which defaults to
``ledger_client.commit_transaction``, the gRPC bridge) is replaced by an
in-process stub returning a successful :class:`~finops_api.ledger_client.LedgerCommitResult`,
and ``override_fn`` is replaced by an in-process stub for the reconciliation
override path — so no real gRPC ledger is required. The ``LM_Backend`` is a
deterministic, network-free :class:`~finops_api.copilot.lm_config.MockLM`
bound via :func:`~finops_api.copilot.lm_config.build_mock_lm`.

Fixture
-------
A single PostgreSQL container is started for the module (mirroring
``test_db_ai_record_tenant_isolation_property.py``): ``upgrade_global_catalog``
is applied once, one ``STARTUP_POOL`` tenant schema is provisioned via
``upgrade_tenant_template`` with a matching ``global_catalog.tenants`` row, the
``AI_Table_Set`` is materialized into the schema from the shared
``tenant_metadata`` under ``schema_translate_map={None: schema}`` (the fixed
spec-1 template revisions predate the AI tables; this spec authors no
migration), and the tenant's ``chart_of_accounts`` is seeded with one row so
grounding resolves real tenant data.

Assertions
----------
* **Accept suggestion → bookManualJournalEntry (Req 4.4, 11.2):** producing a
  ``JOURNAL_ENTRY`` suggestion then accepting it under a context holding
  ``ledger:write`` invokes the commit stub **exactly once** carrying the acting
  ``tenant_id``/``user_id`` from the context, returns a submitted
  :class:`GateResult`, and writes **exactly one** ``COMMAND_SUBMITTED``
  ``ai_action_audit`` row referencing ``bookManualJournalEntry`` in the tenant's
  schema, attributed to the acting identity.
* **Accept reconciliation → overrideAiReconciliation (Req 5.3, 11.2):**
  producing a proposal then accepting it under a context holding
  ``invoice:approve`` invokes the override stub **exactly once** under the
  acting context, records the proposal ``ACCEPTED`` (read back), and writes
  **exactly one** ``COMMAND_SUBMITTED`` row referencing
  ``overrideAiReconciliation`` in the tenant's schema.

Toolchain resilience: if Docker is unavailable the test is skipped rather than
failed, mirroring the repo's existing DB-backed tests.

_Validates: Requirements 4.4, 5.3, 11.2_
"""

from __future__ import annotations

import asyncio
import json
import os
import subprocess
import uuid
from collections.abc import Iterator
from dataclasses import dataclass
from pathlib import Path

import pytest
from sqlalchemy import insert
from sqlalchemy.ext.asyncio import create_async_engine

import dspy

from finops_api.auth import TenantContext
from finops_api.copilot.command_gate import CommandGate, OverrideForwardResult
from finops_api.copilot.engine import (
    BOOK_MANUAL_JOURNAL_ENTRY,
    OVERRIDE_AI_RECONCILIATION,
    SUGGESTION_TYPE_JOURNAL_ENTRY,
    CopilotEngine,
    ProposeReconciliationRequest,
    SuggestionRequest,
)
from finops_api.copilot.lm_config import build_mock_lm
from finops_api.copilot.store import AIRecordStore
from finops_api.copilot.tables import AI_TABLE_SET
from finops_api.db.config import EngineRegistry
from finops_api.db.connection_resolver import resolve_connection
from finops_api.db.migration_runner import (
    upgrade_global_catalog,
    upgrade_tenant_template,
)
from finops_api.db.tables import chart_of_accounts, tenant_metadata
from finops_api.ledger_client import LedgerCommitResult

# Testcontainers + Docker are optional in constrained environments; skip cleanly
# when either the package or a running Docker daemon is absent.
testcontainers_postgres = pytest.importorskip(
    "testcontainers.postgres",
    reason="testcontainers[postgres] is required for the DB-backed integration test",
)
PostgresContainer = testcontainers_postgres.PostgresContainer

import asyncpg  # noqa: E402  (imported after the optional-dependency guard above)


# ---------------------------------------------------------------------------
# Docker discovery helpers (mirrors test_db_ai_record_tenant_isolation_property.py)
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
# Module fixture: one container, catalog + one provisioned + seeded tenant
# ---------------------------------------------------------------------------


@dataclass(frozen=True)
class _Tenant:
    """A provisioned STARTUP_POOL tenant: its catalog id, user, and schema."""

    tenant_id: uuid.UUID
    user_id: uuid.UUID
    schema_name: str


class _DbEnv:
    """A reusable event loop + engines + introspection conn + tenant."""

    def __init__(
        self,
        loop: asyncio.AbstractEventLoop,
        registry: EngineRegistry,
        catalog_engine,
        conn: asyncpg.Connection,
        tenant: _Tenant,
    ) -> None:
        self.loop = loop
        self.registry = registry
        self.catalog_engine = catalog_engine
        self.conn = conn
        self.tenant = tenant
        self.store = AIRecordStore(registry, catalog_engine)

    def run(self, coro) -> object:
        """Drive ``coro`` to completion on the persistent loop."""
        return self.loop.run_until_complete(coro)


@pytest.fixture(scope="module")
def db_env() -> Iterator[_DbEnv]:
    """Start PostgreSQL once, provision + seed one tenant, yield the env.

    A single dedicated event loop owns the migrations, the async engine reused by
    every ``resolve_connection`` call, and the asyncpg introspection connection.
    The catalog set is applied once; one tenant schema is provisioned via
    ``upgrade_tenant_template`` with a matching ``tenants`` row. The
    ``AI_Table_Set`` is then materialized into the schema from the shared
    ``tenant_metadata`` (the fixed template revisions predate the AI tables), and
    ``chart_of_accounts`` is seeded with one row so grounding resolves real data.
    """
    if not _docker_available():
        pytest.skip("Docker is not available; skipping DB-backed integration test")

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

        async def _setup() -> tuple[asyncpg.Connection, _Tenant]:
            await upgrade_global_catalog(engine)

            schema = f"t_{uuid.uuid4().hex}"[:63]
            await upgrade_tenant_template(engine, schema)
            await _create_ai_tables(schema)
            tenant = _Tenant(
                tenant_id=uuid.uuid4(),
                user_id=uuid.uuid4(),
                schema_name=schema,
            )

            conn = await asyncpg.connect(raw_dsn)
            await conn.execute(
                """
                INSERT INTO global_catalog.tenants
                    (id, name, target_schema_name)
                VALUES ($1, $2, $3)
                """,
                tenant.tenant_id,
                f"tenant-{tenant.tenant_id.hex[:8]}",
                tenant.schema_name,
            )

            # Seed one chart_of_accounts row through the real resolver so the
            # grounding snapshot resolves genuine tenant data.
            ctx = TenantContext(
                user_id=str(tenant.user_id),
                tenant_id=str(tenant.tenant_id),
                schema_name=tenant.schema_name,
                scopes=[],
            )
            async with resolve_connection(registry, engine, ctx) as seed_conn:
                await seed_conn.execute(
                    insert(chart_of_accounts).values(
                        id=uuid.uuid4(),
                        account_number="6000",
                        account_name="seed-account",
                        account_type="EXPENSE",
                    )
                )
                await seed_conn.commit()

            return conn, tenant

        conn, tenant = loop.run_until_complete(_setup())
        env = _DbEnv(loop, registry, engine, conn, tenant)
        try:
            yield env
        finally:
            loop.run_until_complete(conn.close())
            loop.run_until_complete(engine.dispose())
            loop.close()


# ---------------------------------------------------------------------------
# Helpers
# ---------------------------------------------------------------------------


def _acting_context(tenant: _Tenant) -> TenantContext:
    """Build the acting context holding both command scopes.

    A single context carries ``ledger:write`` (for the journal-entry accept) and
    ``invoice:approve`` (for the reconciliation accept) so each accept flow runs
    with its required scope present; the gate derives identity solely from here.
    """
    return TenantContext(
        user_id=str(tenant.user_id),
        tenant_id=str(tenant.tenant_id),
        schema_name=tenant.schema_name,
        scopes=["ledger:write", "invoice:approve"],
    )


async def _count_command_audits(env: _DbEnv, schema: str, operation_ref: str) -> int:
    """Count ``COMMAND_SUBMITTED`` audit rows referencing ``operation_ref``."""
    value = await env.conn.fetchval(
        f"""
        SELECT count(*) FROM "{schema}".ai_action_audit
        WHERE action_kind = 'COMMAND_SUBMITTED' AND operation_ref = $1
        """,
        operation_ref,
    )
    return int(value)


async def _command_audit_identities(
    env: _DbEnv, schema: str, operation_ref: str
) -> list[tuple[uuid.UUID, uuid.UUID]]:
    """Return ``(tenant_id, user_id)`` for each matching ``COMMAND_SUBMITTED`` row."""
    rows = await env.conn.fetch(
        f"""
        SELECT tenant_id, user_id FROM "{schema}".ai_action_audit
        WHERE action_kind = 'COMMAND_SUBMITTED' AND operation_ref = $1
        """,
        operation_ref,
    )
    return [(row["tenant_id"], row["user_id"]) for row in rows]


# ---------------------------------------------------------------------------
# INTEGRATION test: each accept produces a single audited submission
# ---------------------------------------------------------------------------


def test_audited_accept_flows_single_submission(db_env: _DbEnv) -> None:
    """accept_suggestion/accept_reconciliation each audit one submission (Req 4.4, 5.3, 11.2)."""
    tenant = db_env.tenant
    ctx = _acting_context(tenant)

    # Bind a deterministic, network-free Mock_LM so the real modules run offline.
    # The script is keyed on a token the seeded grounding always carries
    # ("seed-account"), so every internal LM call (categorize, score) returns the
    # scripted output fields — making the modules produce advisory output without
    # contacting any endpoint. ``matched_candidate`` is computed by the module,
    # so only the signatures' declared output fields are scripted here.
    build_mock_lm(
        {
            "seed-account": {
                "reasoning": "deterministic rationale",
                "suggested_account": "6000-Meals",
                "rationale": "scripted advisory rationale",
                "match_confidence": "0.95",
            }
        }
    )

    # The stubbed ledger backend: the gate's real routing forwards to these.
    commit_calls: list[dict] = []
    override_calls: list[dict] = []

    def commit_stub(**kwargs) -> LedgerCommitResult:
        commit_calls.append(kwargs)
        return LedgerCommitResult(success=True, aggregate_version=1, error_details=None)

    def override_stub(*, ctx, payload) -> OverrideForwardResult:  # noqa: A002
        override_calls.append({"ctx": ctx, "payload": payload})
        return OverrideForwardResult(success=True, payload=dict(payload))

    # Real store + real gate (only the ledger backend is stubbed) + real engine.
    store = AIRecordStore(db_env.registry, db_env.catalog_engine)
    gate = CommandGate(store, commit_fn=commit_stub, override_fn=override_stub)
    engine = CopilotEngine(db_env.registry, db_env.catalog_engine, store=store, gate=gate)

    schema = tenant.schema_name

    async def _exercise() -> None:
        # -- 1. accept_suggestion → bookManualJournalEntry ------------------
        suggestion = await engine.suggest(
            ctx,
            SuggestionRequest(
                transaction_text="Team lunch at the deli",
                suggestion_type=SUGGESTION_TYPE_JOURNAL_ENTRY,
                proposed_amount="1200.0000",
            ),
        )
        assert suggestion.suggestion_type == SUGGESTION_TYPE_JOURNAL_ENTRY

        result = await engine.accept_suggestion(ctx, suggestion.id)

        # The action was forwarded through the real gate to the stubbed ledger.
        assert result.submitted is True
        assert result.authorization_denied is False
        assert result.audit_id is not None

        # The commit stub was called exactly once under the acting context.
        assert len(commit_calls) == 1
        commit_kwargs = commit_calls[0]
        assert commit_kwargs["tenant_id"] == str(ctx.tenant_id)
        assert commit_kwargs["user_id"] == str(ctx.user_id)
        # The monetary amount crosses the gate as an exact Monetary_String.
        assert "1200.0000" in commit_kwargs["raw_json_payload"]

        # Exactly ONE COMMAND_SUBMITTED audit referencing bookManualJournalEntry
        # was written in the tenant scope, attributed to the acting identity.
        assert (
            await _count_command_audits(db_env, schema, BOOK_MANUAL_JOURNAL_ENTRY)
            == 1
        )
        je_identities = await _command_audit_identities(
            db_env, schema, BOOK_MANUAL_JOURNAL_ENTRY
        )
        assert je_identities == [(tenant.tenant_id, tenant.user_id)]

        # -- 2. accept_reconciliation → overrideAiReconciliation ------------
        proposal = await engine.propose_reconciliation(
            ctx,
            ProposeReconciliationRequest(
                bank_transaction_id=uuid.uuid4(),
                bank_transaction="ACME CORP INV 42",
                candidates=[(uuid.uuid4(), "Acme Corp invoice #42")],
                proposed_amount="500.0000",
            ),
        )

        recon_result = await engine.accept_reconciliation(
            ctx, proposal.id, "manual review confirms the match"
        )

        # The override was forwarded through the real gate to the stubbed path.
        assert recon_result.submitted is True
        assert recon_result.authorization_denied is False

        # The override stub was called exactly once under the acting context.
        assert len(override_calls) == 1
        override_ctx = override_calls[0]["ctx"]
        assert override_ctx.tenant_id == ctx.tenant_id
        assert override_ctx.user_id == ctx.user_id
        override_payload = override_calls[0]["payload"]
        assert override_payload["bankTransactionId"] == str(proposal.bank_transaction_id)
        assert override_payload["matchedSystemEntityId"] == str(
            proposal.matched_system_entity_id
        )
        assert override_payload["overrideReason"] == "manual review confirms the match"

        # The proposal is recorded ACCEPTED (read it back from the tenant scope).
        read_back = await store.read_proposal(ctx, proposal.id)
        assert read_back.outcome == "ACCEPTED"

        # Exactly ONE COMMAND_SUBMITTED audit referencing overrideAiReconciliation.
        assert (
            await _count_command_audits(db_env, schema, OVERRIDE_AI_RECONCILIATION)
            == 1
        )
        recon_identities = await _command_audit_identities(
            db_env, schema, OVERRIDE_AI_RECONCILIATION
        )
        assert recon_identities == [(tenant.tenant_id, tenant.user_id)]

    try:
        db_env.run(_exercise())
    finally:
        # Unbind the global LM so no binding leaks to other tests.
        dspy.configure(lm=None)
