"""DB-backed INTEGRATION test for an end-to-end async automation run.

# Feature: ai-copilot-dspy, Task 12.5: end-to-end async automation run

**Scenario (single, not a property):** persist one ``Automation_Definition``
whose terminal ``action`` maps to an ``Authorized_Command_Path`` command
(``bookManualJournalEntry``), grant its required ``Operation_Scope``
(``ledger:write``) on the owning :class:`~finops_api.auth.TenantContext`, and
trigger it through the real :class:`~finops_api.copilot.automation.AutomationRunner`
against a **stubbed** ledger. The test asserts the full async lifecycle wires
together end to end:

* **Req 8.1 — async run created.** ``trigger`` creates a single
  ``Automation_Run`` in the owning tenant's scope and executes the definition's
  ordered steps; ``await_completion=True`` runs the execution synchronously to a
  terminal status so the finalized run is observable with no background loop.
* **Req 8.2 — exactly one terminal status.** Reading the finalized run back from
  ``ai_automation_runs`` shows **exactly one** row for the definition, carrying
  the terminal status ``SUCCEEDED`` (never the in-flight ``RUNNING``), with
  ``finished_at`` recorded.
* **Req 8.3 — command-mapped step routed through the command path under the
  owning context, audited.** The command-mapped action is enacted **only** by
  routing it through the single :class:`~finops_api.copilot.command_gate.CommandGate`
  under the owning context: the stub ledger commit backend is invoked **exactly
  once** with the acting identity derived solely from ``ctx``
  (``tenant_id`` / ``user_id``), and a ``COMMAND_SUBMITTED`` ``ai_action_audit``
  row referencing ``bookManualJournalEntry`` exists whose id equals the run's
  ``submitted_action_ref`` (the audited submission).

The run uses a **real** :class:`AIRecordStore` and a **real**
:class:`CommandGate` backed by an ephemeral PostgreSQL (Testcontainers), so
``create_run`` / ``finalize_run`` and the ``COMMAND_SUBMITTED`` audit actually
persist in the owning tenant's schema. The gate's two ``Authorized_Command_Path``
backends are replaced by **stubs/spies** (``commit_fn`` / ``override_fn``) so no
real ledger backend is needed and the single forwarded submission is observable.
The grounding builder is a fixed, network-free fake (no real ledger read is
needed for this integration scenario), so the default tolerant step runner drives
the run deterministically without contacting any LM.

The DB fixture mirrors ``test_db_automation_run_terminal_status_property.py``
exactly for the Testcontainers setup: one container for the module,
``upgrade_global_catalog`` once, a ``STARTUP_POOL`` tenant schema provisioned via
``upgrade_tenant_template`` (with a matching ``global_catalog.tenants`` row), and
the ``AI_Table_Set`` materialized into that schema from the shared spec-1
``tenant_metadata`` via ``schema_translate_map``. This spec authors no migration
of its own; if Docker is unavailable the test skips cleanly.

_Requirements: 8.1, 8.2, 8.3_
"""

from __future__ import annotations

import asyncio
import json
import os
import subprocess
import uuid
from collections.abc import Iterator
from dataclasses import dataclass, field
from pathlib import Path

import pytest
from sqlalchemy.ext.asyncio import create_async_engine

from finops_api.auth import TenantContext
from finops_api.copilot.automation import AutomationRunner
from finops_api.copilot.command_gate import (
    ACTION_SCOPES,
    CommandGate,
    OverrideForwardResult,
)
from finops_api.copilot.grounding import GroundingContext
from finops_api.copilot.models import (
    ACTION_KIND_COMMAND_SUBMITTED,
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
    reason="testcontainers[postgres] is required for the DB-backed integration test",
)
PostgresContainer = testcontainers_postgres.PostgresContainer

import asyncpg  # noqa: E402  (imported after the optional-dependency guard above)

#: The command the automation's terminal action maps to, and its required scope.
_COMMAND_ACTION = "bookManualJournalEntry"
_REQUIRED_SCOPE = ACTION_SCOPES[_COMMAND_ACTION]  # "ledger:write"


# ---------------------------------------------------------------------------
# Docker discovery helpers (mirrors test_db_automation_run_terminal_status_property.py)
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
# Stub command-path backends (replace the real Authorized_Command_Path)
# ---------------------------------------------------------------------------


@dataclass
class _CommandSpies:
    """Records every call the gate forwards to either command-path backend."""

    commit_calls: list[dict] = field(default_factory=list)
    override_calls: list[dict] = field(default_factory=list)

    def commit_fn(self, **kwargs) -> LedgerCommitResult:
        """Stub for ``bookManualJournalEntry`` → ``commit_transaction``."""
        self.commit_calls.append(kwargs)
        return LedgerCommitResult(success=True, aggregate_version=1, error_details=None)

    def override_fn(self, *, ctx: TenantContext, payload: dict) -> OverrideForwardResult:
        """Stub for ``overrideAiReconciliation`` → the override path."""
        self.override_calls.append({"ctx": ctx, "payload": dict(payload)})
        return OverrideForwardResult(success=True, payload=dict(payload))

    @property
    def total_calls(self) -> int:
        return len(self.commit_calls) + len(self.override_calls)


# ---------------------------------------------------------------------------
# Module fixture: one container, catalog + one provisioned tenant
# ---------------------------------------------------------------------------


@dataclass(frozen=True)
class _Tenant:
    """A provisioned STARTUP_POOL tenant: its catalog id and its own schema."""

    tenant_id: uuid.UUID
    schema_name: str


class _DbEnv:
    """A reusable event loop + engines + connection + provisioned tenant."""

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
    """Start PostgreSQL once, provision a tenant with AI tables, yield env."""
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
            tenant = _Tenant(tenant_id=uuid.uuid4(), schema_name=schema)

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


def _context_for(tenant: _Tenant, scopes: list[str]) -> TenantContext:
    """Build an owning ``TenantContext`` carrying the tenant's id/schema + scopes.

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


def _command_payload() -> dict:
    """A ``bookManualJournalEntry`` payload whose money is exact Monetary_Strings."""
    return {
        "lines": [
            {"accountId": str(uuid.uuid4()), "debit": "1200.0000", "credit": "0.0000"},
            {"accountId": str(uuid.uuid4()), "debit": "0.0000", "credit": "1200.0000"},
        ],
        "memo": "automation-booked",
    }


async def _all_runs_for_definition(env: _DbEnv, schema: str, definition_id: uuid.UUID):
    """Return every ``ai_automation_runs`` row for ``definition_id`` in ``schema``."""
    return await env.conn.fetch(
        f'SELECT id, status, finished_at, submitted_action_ref '
        f'FROM "{schema}".ai_automation_runs WHERE definition_id = $1',
        definition_id,
    )


async def _command_audit_rows(env: _DbEnv, schema: str):
    """Return every ``COMMAND_SUBMITTED`` ``ai_action_audit`` row in ``schema``."""
    return await env.conn.fetch(
        f'SELECT id, tenant_id, user_id, action_kind, operation_ref '
        f'FROM "{schema}".ai_action_audit WHERE action_kind = $1',
        ACTION_KIND_COMMAND_SUBMITTED,
    )


# ---------------------------------------------------------------------------
# INTEGRATION: end-to-end async automation run through the command path
# ---------------------------------------------------------------------------


def test_end_to_end_async_automation_run_produces_audited_command_submission(
    db_env: _DbEnv,
) -> None:
    """A triggered automation whose action maps to a command runs end to end to a
    single ``SUCCEEDED`` run with an audited command submission (Req 8.1-8.3)."""
    tenant = db_env.tenant
    schema = tenant.schema_name

    # Grant the command's required scope so the gate forwards the submission.
    ctx = _context_for(tenant, [_REQUIRED_SCOPE])

    # Real store + real gate, with the command path stubbed so the single
    # forwarded submission is observable and no real ledger backend is needed.
    spies = _CommandSpies()
    gate = CommandGate(
        db_env.store,
        commit_fn=spies.commit_fn,
        override_fn=spies.override_fn,
    )
    runner = AutomationRunner(
        db_env.registry,
        db_env.catalog_engine,
        store=db_env.store,
        gate=gate,
        grounding_fn=_fake_grounding,
    )

    async def _check() -> None:
        # Persist a definition whose terminal action maps to a command (Req 7 →
        # the input this run consumes), recording the required scope.
        saved = await db_env.store.save_automation(
            ctx,
            AutomationDefinition(
                name="book-journal-automation",
                trigger={"kind": "schedule"},
                steps=[{"module": "SuggestionModule"}],
                action={
                    "name": _COMMAND_ACTION,
                    "payload": _command_payload(),
                    "aggregate_id": str(uuid.uuid4()),
                    "expected_version": 0,
                },
                required_scope=_REQUIRED_SCOPE,
            ),
        )

        # Trigger the automation; await_completion runs the async execution
        # synchronously to a terminal status (Req 8.1).
        run_id = await runner.trigger(ctx, saved.id, await_completion=True)

        # Req 8.1 + 8.2 — EXACTLY ONE run exists for the definition in the owning
        # scope, finalized to the single terminal status SUCCEEDED (not RUNNING).
        runs = await _all_runs_for_definition(db_env, schema, saved.id)
        assert len(runs) == 1, "exactly one Automation_Run must exist for the definition"
        run = runs[0]
        assert run["id"] == run_id
        assert run["status"] == RUN_STATUS_SUCCEEDED
        assert run["finished_at"] is not None, "a finalized run records finished_at"

        # Req 8.3 — the command-mapped step was enacted only via the command path
        # under the owning context: the stub ledger commit fired exactly once and
        # the override path was never used.
        assert len(spies.commit_calls) == 1, "the command path forwarded exactly once"
        assert len(spies.override_calls) == 0
        assert spies.total_calls == 1

        # The acting identity forwarded to the command path derives solely from
        # ctx (never a definition- or model-supplied field).
        forwarded = spies.commit_calls[0]
        assert forwarded["tenant_id"] == str(ctx.tenant_id)
        assert forwarded["user_id"] == str(ctx.user_id)

        # Req 8.3 — the submission is audited: exactly one COMMAND_SUBMITTED audit
        # row exists, attributed to the acting identity and referencing the
        # operation, and the run's submitted_action_ref points at that audit id.
        audit_rows = await _command_audit_rows(db_env, schema)
        assert len(audit_rows) == 1, "exactly one COMMAND_SUBMITTED audit row"
        audit = audit_rows[0]
        assert str(audit["tenant_id"]) == ctx.tenant_id
        assert str(audit["user_id"]) == ctx.user_id
        assert audit["operation_ref"] == _COMMAND_ACTION
        assert run["submitted_action_ref"] == audit["id"], (
            "the run's submitted_action_ref must reference the submission's audit id"
        )

    db_env.run(_check())


if __name__ == "__main__":  # pragma: no cover - manual ad-hoc run helper
    raise SystemExit(pytest.main([__file__, "-q"]))
