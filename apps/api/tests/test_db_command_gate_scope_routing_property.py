"""DB-backed property test for scope-gated command routing through the gate.

# Feature: ai-copilot-dspy, Property 7: Scope-gated actions are routed through the command path or denied

**Property:** for any copilot-initiated ``ScopeGatedAction`` (both
``bookManualJournalEntry`` and ``overrideAiReconciliation``) and any acting
``TenantContext``, the :class:`CommandGate` submits the action through the
``Authorized_Command_Path`` **iff** the action's required ``Operation_Scope``
(``ledger:write`` / ``invoice:approve``) is present in ``ctx.scopes``:

    ∀ action, ctx:
        required = ACTION_SCOPES[action.name]
        if required ∈ ctx.scopes:
            the command path is invoked exactly once,
            GateResult.submitted is True,
            a COMMAND_SUBMITTED audit row is persisted in the acting scope, and
            the forwarded call carries the action's required fields under ctx
            (tenant_id / user_id derived solely from ctx);
        else:
            GateResult.authorization_denied is True, submitted is False,
            the command path is NOT invoked, and no audit row is written.

The routing logic is exercised against a **real** ``AIRecordStore`` backed by an
ephemeral PostgreSQL (Testcontainers), so the ``COMMAND_SUBMITTED`` audit
actually persists when the action is submitted and zero audit rows exist when it
is denied. The two ``Authorized_Command_Path`` backends are replaced by **spies**
(``commit_fn`` / ``override_fn``) that record their calls and return a neutral
result, so no real ledger or override backend is needed; this isolates the
gate's scope-check + audit + forward behavior.

The DB fixture mirrors ``test_db_ai_record_tenant_isolation_property.py`` exactly:
one container for the module, ``upgrade_global_catalog`` once, a pool of distinct
``STARTUP_POOL`` tenant schemas provisioned via ``upgrade_tenant_template`` (each
with a matching ``global_catalog.tenants`` row), and the ``AI_Table_Set``
materialized into each schema from the shared ``tenant_metadata`` (the spec-1
``Tenant_Schema_Template``'s ``MetaData``) via ``schema_translate_map``. This
spec authors no migration of its own; if Docker is unavailable the test skips.

**Validates: Requirements 4.4, 5.3, 5.4, 5.5, 6.3, 6.4, 8.3, 8.4, 9.2, 9.3, 9.4, 9.5**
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
from hypothesis import HealthCheck, given, settings
from hypothesis import strategies as st
from sqlalchemy.ext.asyncio import create_async_engine

from finops_api.auth import TenantContext
from finops_api.copilot.command_gate import ACTION_SCOPES, CommandGate, OverrideForwardResult
from finops_api.copilot.models import ScopeGatedAction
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

#: The scope universe Hypothesis draws acting scopes from. It includes both
#: gate-relevant scopes plus unrelated ones so the generator naturally covers
#: "required present", "required absent but other scopes held", and "no scopes".
_SCOPE_UNIVERSE = ["ledger:write", "invoice:approve", "report:read", "tenant:admin"]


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
    """Start PostgreSQL once, provision a tenant pool with AI tables, yield env."""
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
    parses it as a UUID for audit attribution columns) succeeds.
    """
    return TenantContext(
        user_id=str(uuid.uuid4()),
        tenant_id=str(tenant.tenant_id),
        schema_name=tenant.schema_name,
        scopes=list(scopes),
    )


async def _count_submitted_audit(env: _DbEnv, schema: str) -> int:
    """Count COMMAND_SUBMITTED ``ai_action_audit`` rows in ``schema``."""
    value = await env.conn.fetchval(
        f"SELECT count(*) FROM \"{schema}\".ai_action_audit "
        "WHERE action_kind = 'COMMAND_SUBMITTED'"
    )
    return int(value)


async def _audit_row(env: _DbEnv, schema: str, audit_id: uuid.UUID):
    """Fetch one ``ai_action_audit`` row by id from ``schema`` (or ``None``)."""
    return await env.conn.fetchrow(
        f'SELECT * FROM "{schema}".ai_action_audit WHERE id = $1', audit_id
    )


async def _clear_audit(env: _DbEnv, schema: str) -> None:
    """Delete every ``ai_action_audit`` row in ``schema`` (keep the pool clean)."""
    await env.conn.execute(f'DELETE FROM "{schema}".ai_action_audit')


# ---------------------------------------------------------------------------
# Generators
# ---------------------------------------------------------------------------

_action_names = st.sampled_from(sorted(ACTION_SCOPES.keys()))

# Arbitrary acting scope sets drawn from the universe; this naturally covers the
# required-present and required-absent partitions for both actions.
_scope_sets = st.lists(st.sampled_from(_SCOPE_UNIVERSE), unique=True, max_size=4)

_tenant_indices = st.integers(min_value=0, max_value=_POOL_SIZE - 1)

_HEALTH = [HealthCheck.function_scoped_fixture]


def _build_action(name: str) -> tuple[ScopeGatedAction, dict]:
    """Build a ``ScopeGatedAction`` for ``name`` plus its expected required fields.

    Monetary payload fields are ``Monetary_String``s (never ``float``) so the
    gate's float-rejection guard never trips for a legitimate action.
    """
    if name == "bookManualJournalEntry":
        payload = {
            "lines": [
                {"accountId": str(uuid.uuid4()), "debit": "1200.0000", "credit": "0.0000"},
                {"accountId": str(uuid.uuid4()), "debit": "0.0000", "credit": "1200.0000"},
            ],
            "memo": "advisory-accepted",
        }
        action = ScopeGatedAction(
            name=name,
            payload=payload,
            aggregate_id=str(uuid.uuid4()),
            expected_version=3,
        )
        return action, payload
    # overrideAiReconciliation
    payload = {
        "bankTransactionId": str(uuid.uuid4()),
        "matchedSystemEntityId": str(uuid.uuid4()),
        "overrideReason": "manual confirmation",
    }
    action = ScopeGatedAction(
        name=name,
        payload=payload,
        aggregate_id=str(uuid.uuid4()),
        expected_version=0,
    )
    return action, payload


# ---------------------------------------------------------------------------
# Property: scope-gated actions are routed through the command path or denied
# ---------------------------------------------------------------------------


@settings(max_examples=100, deadline=None, suppress_health_check=_HEALTH)
@given(action_name=_action_names, scopes=_scope_sets, tenant_index=_tenant_indices)
def test_scope_gated_actions_route_or_deny(
    db_env: _DbEnv,
    action_name: str,
    scopes: list[str],
    tenant_index: int,
) -> None:
    """Action is submitted iff its required scope is present (Req 9.2-9.5, 5.3-5.5)."""
    tenant = db_env.tenants[tenant_index]
    required = ACTION_SCOPES[action_name]
    expected_present = required in scopes

    ctx = _context_for(tenant, scopes)
    action, payload = _build_action(action_name)

    spies = _CommandSpies()
    gate = CommandGate(
        db_env.store,
        commit_fn=spies.commit_fn,
        override_fn=spies.override_fn,
    )

    async def _check() -> None:
        try:
            before = await _count_submitted_audit(db_env, tenant.schema_name)
            result = await gate.submit(ctx, action)
            after = await _count_submitted_audit(db_env, tenant.schema_name)

            if expected_present:
                # --- Routed through the Authorized_Command_Path ------------
                assert result.submitted is True
                assert result.authorization_denied is False
                assert spies.total_calls == 1, "command path must be invoked exactly once"
                assert (after - before) == 1, "exactly one COMMAND_SUBMITTED audit row"

                # A COMMAND_SUBMITTED audit row persisted in the acting scope,
                # attributed to the acting identity from ctx.
                assert result.audit_id is not None
                row = await _audit_row(db_env, tenant.schema_name, result.audit_id)
                assert row is not None
                assert row["action_kind"] == "COMMAND_SUBMITTED"
                assert row["operation_ref"] == action_name
                assert str(row["tenant_id"]) == ctx.tenant_id
                assert str(row["user_id"]) == ctx.user_id

                # The forwarded call carries the action's required fields under
                # the acting context (identity derived solely from ctx).
                if action_name == "bookManualJournalEntry":
                    assert len(spies.commit_calls) == 1
                    call = spies.commit_calls[0]
                    assert call["tenant_id"] == str(ctx.tenant_id)
                    assert call["user_id"] == str(ctx.user_id)
                    assert call["command_type"] == "BookManualJournalEntry"
                    assert call["aggregate_id"] == action.aggregate_id
                    assert call["expected_version"] == action.expected_version
                    assert json.loads(call["raw_json_payload"]) == payload
                else:
                    assert len(spies.override_calls) == 1
                    call = spies.override_calls[0]
                    # Identity is the acting context itself.
                    assert call["ctx"].tenant_id == ctx.tenant_id
                    assert call["ctx"].user_id == ctx.user_id
                    # Required override fields carried under ctx.
                    assert call["payload"]["bankTransactionId"] == payload["bankTransactionId"]
                    assert (
                        call["payload"]["matchedSystemEntityId"]
                        == payload["matchedSystemEntityId"]
                    )
                    assert call["payload"]["overrideReason"] == payload["overrideReason"]
            else:
                # --- Denied before submission ------------------------------
                assert result.authorization_denied is True
                assert result.submitted is False
                assert result.status is None
                assert result.audit_id is None
                # Command path NOT invoked and no ledger change.
                assert spies.total_calls == 0
                # No audit row written for a denied action.
                assert (after - before) == 0
        finally:
            await _clear_audit(db_env, tenant.schema_name)

    db_env.run(_check())
