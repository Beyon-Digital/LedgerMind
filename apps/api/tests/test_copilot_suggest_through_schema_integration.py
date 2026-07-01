"""INTEGRATION test for a copilot operation through the assembled schema (task 14.3).

**INTEGRATION:** execute the ``copilotSuggest`` mutation through the **assembled
Strawberry schema** (:data:`finops_api.graphql_schema.schema`) under a valid
:class:`~finops_api.auth.TenantContext`, asserting that an advisory
:class:`~finops_api.copilot.models.Suggestion` carrying ``Monetary_String``
amounts is returned and audited, with **no ledger write** and **no command
submitted** — exercising the real GraphQL field → ``TenantContextRequired``
guard → resolver → :class:`~finops_api.copilot.engine.CopilotEngine` →
:class:`~finops_api.copilot.store.AIRecordStore` path end to end (Req 6.6, 4.2).

What is real vs. stubbed
------------------------
The whole perimeter runs for real: the request is executed through the live
``schema`` (so the copilot fields merged onto the root ``Mutation`` are
exercised), the ``TenantContextRequired`` BOLA guard runs ahead of the resolver,
and the resolver delegates to a **real** ``CopilotEngine`` wired with a **real**
``AIRecordStore`` against an ephemeral PostgreSQL. Only two seams are
substituted for an offline, ledger-free integration test:

* The ``LM_Backend`` is a deterministic, network-free
  :class:`~finops_api.copilot.lm_config.MockLM` scripted on the seeded grounding
  token (``build_mock_lm``), so the real ``SuggestionModule`` produces advisory
  output without contacting any endpoint.
* The single :class:`~finops_api.copilot.command_gate.CommandGate` is wired with
  **spy** ``commit_fn``/``override_fn`` so no real ledger is touched; producing a
  suggestion is advisory-only and must never call them.

The engine is injected into the resolver path via
:func:`finops_api.copilot.graphql.reset_engine`, the single construction seam the
resolvers depend on, and cleared again afterward.

Fixture
-------
A single PostgreSQL container is started for the module (mirroring
``test_copilot_accept_flows_audited_integration.py``): ``upgrade_global_catalog``
is applied once, one ``STARTUP_POOL`` tenant schema is provisioned via
``upgrade_tenant_template`` with a matching ``global_catalog.tenants`` row, the
``AI_Table_Set`` is materialized into the schema from the shared
``tenant_metadata`` under ``schema_translate_map={None: schema}`` (the fixed
spec-1 template revisions predate the AI tables; this spec authors no
migration), and ``chart_of_accounts`` is seeded with one row so grounding
resolves real tenant data.

Assertions (Req 4.2, 6.6)
-------------------------
* The GraphQL result has **no errors** and returns an advisory ``Suggestion``.
* ``proposedAmount`` is rendered as a ``Monetary_String`` — a string with four
  fractional digits (``"1200.0000"``), never a binary float.
* Exactly one ``PRODUCED`` ``ai_action_audit`` row for the ``SUGGESTION``
  capability was written in the tenant's schema, attributed to the acting
  identity.
* **No** ledger row was written: ``events`` and ``projected_ledger_entries``
  hold zero rows and ``chart_of_accounts`` is unchanged (the single seed row).
* The spy command gate forwarders were **never** called — producing a
  suggestion submits no command (advisory-only, Req 4.2).

Toolchain resilience: if Docker is unavailable the test is skipped rather than
failed, mirroring the repo's existing DB-backed tests.

_Validates: Requirements 4.2, 6.6_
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
from finops_api.copilot import graphql as copilot_graphql
from finops_api.copilot.command_gate import CommandGate, OverrideForwardResult
from finops_api.copilot.engine import CopilotEngine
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
from finops_api.graphql_schema import schema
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
# Docker discovery helpers (mirrors test_copilot_accept_flows_audited_integration.py)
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

        async def _create_ai_tables(schema_name: str) -> None:
            """Materialize the AI_Table_Set into ``schema_name`` from tenant_metadata."""
            async with engine.connect() as connection:
                connection = await connection.execution_options(
                    schema_translate_map={None: schema_name}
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

            schema_name = f"t_{uuid.uuid4().hex}"[:63]
            await upgrade_tenant_template(engine, schema_name)
            await _create_ai_tables(schema_name)
            tenant = _Tenant(
                tenant_id=uuid.uuid4(),
                user_id=uuid.uuid4(),
                schema_name=schema_name,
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
            # grounding snapshot resolves genuine tenant data the Mock_LM keys on.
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

#: The copilotSuggest mutation document executed through the assembled schema.
_SUGGEST_MUTATION = """
mutation Suggest($tenantId: ID!, $input: CopilotSuggestInput!) {
  copilotSuggest(tenantId: $tenantId, input: $input) {
    id
    suggestionType
    payload
    proposedAmount
    status
  }
}
"""


async def _count_rows(env: _DbEnv, schema_name: str, table: str) -> int:
    """Count all rows of ``table`` in ``schema_name``."""
    value = await env.conn.fetchval(f'SELECT count(*) FROM "{schema_name}".{table}')
    return int(value)


async def _produced_suggestion_audits(
    env: _DbEnv, schema_name: str
) -> list[tuple[uuid.UUID, uuid.UUID]]:
    """Return ``(tenant_id, user_id)`` for each PRODUCED SUGGESTION audit row."""
    rows = await env.conn.fetch(
        f"""
        SELECT tenant_id, user_id FROM "{schema_name}".ai_action_audit
        WHERE action_kind = 'PRODUCED' AND capability = 'SUGGESTION'
        """,
    )
    return [(row["tenant_id"], row["user_id"]) for row in rows]


# ---------------------------------------------------------------------------
# INTEGRATION test: copilotSuggest through the schema is advisory + audited
# ---------------------------------------------------------------------------


def test_copilot_suggest_through_schema_is_advisory_and_audited(db_env: _DbEnv) -> None:
    """copilotSuggest through the schema returns an audited advisory Suggestion with no ledger write (Req 4.2, 6.6)."""
    tenant = db_env.tenant
    schema_name = tenant.schema_name

    # The acting context resolved by the Auth_Guard; identity derives solely
    # from here. No scopes are needed — producing a suggestion is advisory-only.
    ctx = TenantContext(
        user_id=str(tenant.user_id),
        tenant_id=str(tenant.tenant_id),
        schema_name=tenant.schema_name,
        scopes=[],
    )

    # Bind a deterministic, network-free Mock_LM keyed on the seeded grounding
    # token ("seed-account") so the real SuggestionModule produces advisory
    # output offline. Only the signature's declared output fields are scripted.
    build_mock_lm(
        {
            "seed-account": {
                "reasoning": "deterministic rationale",
                "suggested_account": "6000-Meals",
                "rationale": "scripted advisory rationale",
            }
        }
    )

    # Spy command path: producing a suggestion must never forward to the ledger.
    commit_calls: list[dict] = []
    override_calls: list[dict] = []

    def commit_spy(**kwargs) -> LedgerCommitResult:
        commit_calls.append(kwargs)
        return LedgerCommitResult(success=True, aggregate_version=1, error_details=None)

    def override_spy(*, ctx, payload) -> OverrideForwardResult:  # noqa: A002
        override_calls.append({"ctx": ctx, "payload": payload})
        return OverrideForwardResult(success=True, payload=dict(payload))

    # Real store + real gate (only the ledger backend is spied) + real engine,
    # injected via the single resolver construction seam (reset_engine).
    store = AIRecordStore(db_env.registry, db_env.catalog_engine)
    gate = CommandGate(store, commit_fn=commit_spy, override_fn=override_spy)
    engine = CopilotEngine(
        db_env.registry, db_env.catalog_engine, store=store, gate=gate
    )
    copilot_graphql.reset_engine(engine)

    variables = {
        "tenantId": str(tenant.tenant_id),
        "input": {
            "transactionText": "Team lunch at the deli",
            "suggestionType": "JOURNAL_ENTRY",
            "proposedAmount": "1200.0000",  # Monetary_String — four decimals
        },
    }

    # Ledger-table baselines (chart_of_accounts seeded with exactly one row).
    async def _baseline() -> tuple[int, int, int]:
        return (
            await _count_rows(db_env, schema_name, "events"),
            await _count_rows(db_env, schema_name, "projected_ledger_entries"),
            await _count_rows(db_env, schema_name, "chart_of_accounts"),
        )

    try:
        events_before, ple_before, coa_before = db_env.run(_baseline())
        assert coa_before == 1  # the single seeded row

        # Execute copilotSuggest through the ASSEMBLED schema under the context.
        result = db_env.run(
            schema.execute(
                _SUGGEST_MUTATION,
                variable_values=variables,
                context_value={"tenant_context": ctx},
            )
        )

        # -- No GraphQL errors; advisory Suggestion returned ----------------
        assert result.errors is None, f"unexpected GraphQL errors: {result.errors}"
        assert result.data is not None
        suggestion = result.data["copilotSuggest"]
        assert suggestion["suggestionType"] == "JOURNAL_ENTRY"
        assert suggestion["status"] == "PENDING"  # advisory, not applied
        assert suggestion["id"]

        # -- proposedAmount is a Monetary_String (string, four decimals) ----
        proposed_amount = suggestion["proposedAmount"]
        assert isinstance(proposed_amount, str)
        assert proposed_amount == "1200.0000"
        # A string with exactly four fractional digits — never a binary float.
        assert "." in proposed_amount
        assert len(proposed_amount.split(".")[1]) == 4

        # -- Exactly one PRODUCED SUGGESTION audit, attributed to the actor --
        produced = db_env.run(_produced_suggestion_audits(db_env, schema_name))
        assert produced == [(tenant.tenant_id, tenant.user_id)]

        # -- No ledger write as a direct effect of producing the suggestion -
        events_after, ple_after, coa_after = db_env.run(_baseline())
        assert events_after == events_before == 0
        assert ple_after == ple_before == 0
        assert coa_after == coa_before == 1  # seed unchanged, nothing booked

        # -- No command submitted (advisory-only) ---------------------------
        assert commit_calls == []
        assert override_calls == []
    finally:
        # Clear the injected engine and unbind the global LM so nothing leaks.
        copilot_graphql.reset_engine(None)
        dspy.configure(lm=None)
