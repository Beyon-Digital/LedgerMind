"""DB-backed property test for automation run terminal status + short-circuiting.

# Feature: ai-copilot-dspy, Property 12: Automation runs reach exactly one terminal status with safe short-circuiting

**Property:** for any triggered :class:`AutomationRunner` execution, the
finalized ``Automation_Run`` carries **exactly one** terminal status among
``SUCCEEDED`` / ``FAILED`` / ``BLOCKED`` (never the in-flight ``RUNNING``), and
the run short-circuits *safely*:

    ∀ scenario, owning ctx:
      (a) action maps to a command + ctx HAS the required scope + steps succeed
          ⇒ SUCCEEDED, the gate submitted the action exactly once (the
            command-path spy fired once), submitted_action_ref is recorded;
      (b) action maps to a command + ctx LACKS the required scope
          ⇒ BLOCKED, the gate denied before submission — NO command was
            forwarded (no commit/override spy call) and NO ledger row changed;
      (c) a step raises
          ⇒ FAILED, and gate.submit is NEVER reached (no subsequent submission —
            no command-path spy call) and NO ledger row changed;
      (d) action maps to no command + steps succeed
          ⇒ SUCCEEDED with no submission (gate.submit never reached).

The run is exercised against a **real** :class:`AIRecordStore` backed by an
ephemeral PostgreSQL (Testcontainers), so ``create_run`` / ``finalize_run``
actually persist; the finalized status is asserted by reading the
``ai_automation_runs`` row back through the asyncpg introspection connection
(the store exposes no ``read_run``), exactly as the sibling DB tests introspect
``ai_action_audit``. The owning ``Automation_Definition`` is persisted first via
``store.save_automation`` so ``trigger`` can read it.

``trigger(..., await_completion=True)`` runs the execution synchronously so the
run finalizes deterministically with no background loop. The grounding builder
is a fake returning a fixed :class:`GroundingContext` (no real ledger read is
needed for this property), and the single :class:`CommandGate` is wired with
**spy** ``commit_fn`` / ``override_fn`` backends so a forwarded command is
observable and "no submission / no ledger write" is provable. ``gate.submit``
itself is wrapped by a thin counter so scenarios (c)/(d) can assert it was never
reached. Each tenant schema is seeded with baseline ledger rows once so a
count+content ledger signature can prove the run wrote no ledger table.

The DB fixture mirrors ``test_db_command_gate_scope_routing_property.py`` and
``test_db_ai_record_tenant_isolation_property.py`` exactly: one container for the
module, ``upgrade_global_catalog`` once, a pool of distinct ``STARTUP_POOL``
tenant schemas provisioned via ``upgrade_tenant_template`` (each with a matching
``global_catalog.tenants`` row), and the ``AI_Table_Set`` materialized into each
schema from the shared ``tenant_metadata`` (the spec-1 ``Tenant_Schema_Template``
``MetaData``) via ``schema_translate_map``. This spec authors no migration of its
own; if Docker is unavailable the test skips.

**Validates: Requirements 8.1, 8.2, 8.4, 8.5**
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

import pytest
from hypothesis import HealthCheck, given, settings
from hypothesis import strategies as st
from sqlalchemy.ext.asyncio import create_async_engine

from finops_api.auth import TenantContext
from finops_api.copilot.automation import AutomationRunner
from finops_api.copilot.command_gate import ACTION_SCOPES, CommandGate, OverrideForwardResult
from finops_api.copilot.grounding import GroundingContext
from finops_api.copilot.models import (
    RUN_STATUS_BLOCKED,
    RUN_STATUS_FAILED,
    RUN_STATUS_SUCCEEDED,
    AutomationDefinition,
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

#: The set of terminal statuses a finalized run may carry (Req 8.2).
_TERMINAL = {RUN_STATUS_SUCCEEDED, RUN_STATUS_FAILED, RUN_STATUS_BLOCKED}

#: The three ledger tables a run must NEVER write directly (Req 8.4).
_LEDGER_TABLES = ("events", "chart_of_accounts", "projected_ledger_entries")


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
# Spy command-path backends + submit-counting gate wrapper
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


class _CountingGate:
    """Thin wrapper recording how many times ``submit`` is reached.

    The :class:`AutomationRunner` only ever calls ``gate.submit`` so this duck
    type stands in for a :class:`CommandGate` while letting scenarios (c)/(d)
    assert the gate was never reached (no submission attempted at all).
    """

    def __init__(self, gate: CommandGate) -> None:
        self._gate = gate
        self.submit_calls = 0

    async def submit(self, *args, **kwargs):
        self.submit_calls += 1
        return await self._gate.submit(*args, **kwargs)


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

    A non-empty ledger lets the ledger signature prove the run touches no ledger
    table (rather than trivially comparing two empty tables).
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
                # Seed baseline ledger rows so the ledger signature is non-trivial.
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


# ---------------------------------------------------------------------------
# Helpers
# ---------------------------------------------------------------------------


def _context_for(tenant: _Tenant, scopes: list[str]) -> TenantContext:
    """Build a ``TenantContext`` carrying a tenant's id/schema and acting scopes.

    ``user_id`` is a fresh UUID string so the store's identity derivation (which
    parses it as a UUID for owner/audit columns) succeeds.
    """
    return TenantContext(
        user_id=str(uuid.uuid4()),
        tenant_id=str(tenant.tenant_id),
        schema_name=tenant.schema_name,
        scopes=list(scopes),
    )


def _fake_grounding(registry, catalog, ctx, *, options=None) -> GroundingContext:
    """A fixed, network-free grounding builder (no real ledger read needed)."""
    return GroundingContext(tenant_id=ctx.tenant_id)


async def _read_run_status(env: _DbEnv, schema: str, run_id: uuid.UUID):
    """Read back an ``ai_automation_runs`` row by id from ``schema``.

    The store exposes no ``read_run``; introspect the schema-qualified table via
    the asyncpg connection (as the sibling DB tests do for ``ai_action_audit``).
    """
    return await env.conn.fetchrow(
        f'SELECT status, finished_at, submitted_action_ref '
        f'FROM "{schema}".ai_automation_runs WHERE id = $1',
        run_id,
    )


async def _ledger_signature(env: _DbEnv, schema: str) -> dict[str, str]:
    """Return a count+content signature for each ledger table in ``schema``.

    Combines the row count with an order-independent md5 of every row's full
    text, so ANY insert, update, or delete changes it.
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


async def _cleanup(env: _DbEnv, schema: str) -> None:
    """Delete this example's automation + audit rows (keep the pool clean).

    Runs cascade-delete with their owning definition (FK ``ON DELETE CASCADE``).
    """
    await env.conn.execute(f'DELETE FROM "{schema}".ai_automation_definitions')
    await env.conn.execute(f'DELETE FROM "{schema}".ai_automation_runs')
    await env.conn.execute(f'DELETE FROM "{schema}".ai_action_audit')


def _command_payload(action_name: str) -> dict:
    """A command payload whose monetary fields are exact ``Monetary_String``s."""
    if action_name == "bookManualJournalEntry":
        return {
            "lines": [
                {"accountId": str(uuid.uuid4()), "debit": "1200.0000", "credit": "0.0000"},
                {"accountId": str(uuid.uuid4()), "debit": "0.0000", "credit": "1200.0000"},
            ],
            "memo": "automation-booked",
        }
    return {
        "bankTransactionId": str(uuid.uuid4()),
        "matchedSystemEntityId": str(uuid.uuid4()),
        "overrideReason": "automation confirmation",
    }


# ---------------------------------------------------------------------------
# Generators
# ---------------------------------------------------------------------------

# The four scenarios encoded by the property.
_scenarios = st.sampled_from(("succeed_command", "blocked", "failed", "succeed_no_command"))
_command_actions = st.sampled_from(sorted(ACTION_SCOPES.keys()))
_tenant_indices = st.integers(min_value=0, max_value=_POOL_SIZE - 1)

_HEALTH = [HealthCheck.function_scoped_fixture]


# ---------------------------------------------------------------------------
# Property: automation runs reach exactly one terminal status, short-circuiting safely
# ---------------------------------------------------------------------------


@settings(max_examples=100, deadline=None, suppress_health_check=_HEALTH)
@given(
    scenario=_scenarios,
    command_action=_command_actions,
    tenant_index=_tenant_indices,
)
def test_automation_run_terminal_status_and_short_circuit(
    db_env: _DbEnv,
    scenario: str,
    command_action: str,
    tenant_index: int,
) -> None:
    """A run finalizes with exactly one expected terminal status (Req 8.1-8.5)."""
    tenant = db_env.tenants[tenant_index]
    required = ACTION_SCOPES[command_action]

    # Per-scenario wiring: acting scopes, the definition's action, the step
    # runner, and the expected terminal status.
    if scenario == "succeed_command":
        scopes = [required]
        action = {
            "name": command_action,
            "payload": _command_payload(command_action),
            "aggregate_id": str(uuid.uuid4()),
            "expected_version": 0,
        }
        required_scope = required
        step_runner = None  # default tolerant pass-through (steps succeed)
        expected_status = RUN_STATUS_SUCCEEDED
    elif scenario == "blocked":
        scopes = []  # required scope absent ⇒ gate denies before submission
        action = {
            "name": command_action,
            "payload": _command_payload(command_action),
            "aggregate_id": str(uuid.uuid4()),
            "expected_version": 0,
        }
        required_scope = required
        step_runner = None
        expected_status = RUN_STATUS_BLOCKED
    elif scenario == "failed":
        # Even fully authorized, a raising step short-circuits to FAILED before
        # the gate is ever reached.
        scopes = [required]
        action = {
            "name": command_action,
            "payload": _command_payload(command_action),
            "aggregate_id": str(uuid.uuid4()),
            "expected_version": 0,
        }
        required_scope = required

        def step_runner(ctx, definition, grounding):
            raise RuntimeError("a DSPy_Module step raised")

        expected_status = RUN_STATUS_FAILED
    else:  # succeed_no_command — action maps to no command
        scopes = [required]
        action = {"name": "sendDigestEmail", "payload": {"to": "ops@example.com"}}
        required_scope = None
        step_runner = None
        expected_status = RUN_STATUS_SUCCEEDED

    ctx = _context_for(tenant, scopes)

    spies = _CommandSpies()
    gate = CommandGate(
        db_env.store,
        commit_fn=spies.commit_fn,
        override_fn=spies.override_fn,
    )
    counting_gate = _CountingGate(gate)

    runner_kwargs = dict(
        store=db_env.store,
        gate=counting_gate,
        grounding_fn=_fake_grounding,
    )
    if step_runner is not None:
        runner_kwargs["step_runner"] = step_runner
    runner = AutomationRunner(db_env.registry, db_env.catalog_engine, **runner_kwargs)

    async def _check() -> None:
        try:
            # Persist the owning definition first so trigger can read it back.
            saved = await db_env.store.save_automation(
                ctx,
                AutomationDefinition(
                    name="auto",
                    trigger={"kind": "schedule"},
                    steps=[{"module": "SuggestionModule"}],
                    action=action,
                    required_scope=required_scope,
                ),
            )

            ledger_before = await _ledger_signature(db_env, tenant.schema_name)

            # Synchronous, deterministic finalization (no background loop).
            run_id = await runner.trigger(ctx, saved.id, await_completion=True)

            ledger_after = await _ledger_signature(db_env, tenant.schema_name)

            # The persisted run carries exactly one terminal status, equal to the
            # scenario's expected value, and is no longer RUNNING (finished).
            row = await _read_run_status(db_env, tenant.schema_name, run_id)
            assert row is not None, "the run must be persisted in the owning scope"
            status = row["status"]
            assert status in _TERMINAL, f"status {status!r} is not a terminal value"
            assert status == expected_status, (
                f"scenario {scenario!r}: expected {expected_status!r}, got {status!r}"
            )
            assert row["finished_at"] is not None, "a finalized run records finished_at"

            # No run ever writes a ledger table directly — a ledger effect can
            # only occur via the (spied) command path (Req 8.4).
            assert ledger_after == ledger_before, (
                "an automation run must not write any ledger table directly; "
                f"before={ledger_before} after={ledger_after}"
            )

            if scenario == "succeed_command":
                # The action was forwarded through the gate exactly once.
                assert counting_gate.submit_calls == 1
                assert spies.total_calls == 1, "command path invoked exactly once"
                assert row["submitted_action_ref"] is not None
            elif scenario == "blocked":
                # The gate was asked once but denied before submission: no
                # command was forwarded (Req 8.4).
                assert counting_gate.submit_calls == 1
                assert spies.total_calls == 0, "no command forwarded when BLOCKED"
                assert row["submitted_action_ref"] is None
            elif scenario == "failed":
                # The raising step short-circuited before the gate (Req 8.5).
                assert counting_gate.submit_calls == 0, "gate.submit never reached on FAILED"
                assert spies.total_calls == 0, "no submission after a failing step"
                assert row["submitted_action_ref"] is None
            else:  # succeed_no_command
                # No command-mapped action ⇒ the gate is never reached.
                assert counting_gate.submit_calls == 0
                assert spies.total_calls == 0
                assert row["submitted_action_ref"] is None
        finally:
            await _cleanup(db_env, tenant.schema_name)

    db_env.run(_check())
