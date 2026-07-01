"""DB-backed property test for automation definition round-trip equality.

# Feature: ai-copilot-dspy, Property 11: Automation definitions round-trip exactly

**Property:** for any persisted ``Automation_Definition``, reading it back
returns a definition whose ``trigger``, ordered ``steps``, and ``action`` equal
those persisted, and when the action maps to an ``Authorized_Command_Path``
command the recorded ``required_scope`` equals that operation's required
``Operation_Scope``:

    ∀ definition d created through CopilotEngine.create_automation under a
    TenantContext:
        let r = CopilotEngine.get_automation(ctx, d.id) in
            r.trigger == d.trigger
          ∧ r.steps   == d.steps   (ordered)
          ∧ r.action  == d.action
          ∧ r.required_scope == (ACTION_SCOPES[d.action["name"]]
                                 if d.action maps to a command else None)
        ∧ CopilotEngine.list_automations(ctx) contains r.

This stands up a **real** PostgreSQL via Testcontainers (one container for the
whole module) following ``test_db_ai_record_tenant_isolation_property.py``
exactly: it applies ``upgrade_global_catalog`` once and provisions a tenant
schema via ``upgrade_tenant_template`` with a matching ``global_catalog.tenants``
row (``tier`` defaults to ``STARTUP_POOL``, ``target_schema_name`` equals the
schema). Because the fixed spec-1 ``tenant_template`` migrations predate the
``AI_Table_Set`` and do not create the AI tables, after provisioning the schema
the AI tables are materialized from the shared ``tenant_metadata`` restricted to
``AI_TABLE_SET`` with ``schema_translate_map={None: schema}`` — exactly how the
spec-1 ``Tenant_Schema_Template`` (which owns ``tenant_metadata``) creates them;
this spec authors no migration of its own.

The test uses a **real** :class:`CopilotEngine` over a real
:class:`AIRecordStore` and a real :class:`CommandGate` (grounding/modules are not
needed for ``create_automation``/``get_automation``/``list_automations``). The
store opens every connection through ``resolve_connection`` so all access
resolves within the acting tenant's schema.

Hypothesis (≥100 iterations) generates an :class:`AutomationDefinitionInput`
whose ``trigger`` and ``steps`` are arbitrary JSON-serializable structures
(nested dicts/lists of JSON-safe scalars) and whose ``action`` sometimes carries
a command name (a key of ``ACTION_SCOPES``), sometimes a non-command name, and
sometimes no name at all. Each example deletes the definition it inserted from
the owning schema afterward so no state accumulates across examples.

Toolchain resilience: if Docker is unavailable the test is skipped rather than
failed, mirroring the repo's existing DB-backed tests.

**Validates: Requirements 7.1, 7.4, 7.5**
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
from hypothesis import HealthCheck, given, settings
from hypothesis import strategies as st
from sqlalchemy.ext.asyncio import create_async_engine

from finops_api.auth import TenantContext
from finops_api.copilot.command_gate import ACTION_SCOPES, CommandGate
from finops_api.copilot.engine import AutomationDefinitionInput, CopilotEngine

# Importing the copilot tables registers the AI_Table_Set on the shared spec-1
# ``tenant_metadata`` so ``create_all`` below materializes them per schema —
# exactly as the spec-1 Tenant_Schema_Template will (this spec owns no DDL).
from finops_api.copilot.tables import AI_TABLE_SET
from finops_api.copilot.store import AIRecordStore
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
# Module fixture: one container, catalog + a single provisioned tenant
# ---------------------------------------------------------------------------


@dataclass(frozen=True)
class _Tenant:
    """A provisioned STARTUP_POOL tenant: its catalog id and its own schema."""

    tenant_id: uuid.UUID
    schema_name: str


class _DbEnv:
    """A reusable event loop + engines + connection + a real CopilotEngine."""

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
        store = AIRecordStore(registry, catalog_engine)
        # A real CommandGate over the real store; create/get/list never submit a
        # command, but the engine requires a gate collaborator.
        gate = CommandGate(store)
        self.engine = CopilotEngine(
            registry, catalog_engine, store=store, gate=gate
        )

    def run(self, coro) -> object:
        """Drive ``coro`` to completion on the persistent loop."""
        return self.loop.run_until_complete(coro)


@pytest.fixture(scope="module")
def db_env() -> Iterator[_DbEnv]:
    """Start PostgreSQL once, provision a tenant with AI tables, yield env.

    A single dedicated event loop owns the migrations, the async engine reused by
    every example's ``resolve_connection`` call, and the asyncpg introspection
    connection. The catalog set is applied once; then a single tenant schema is
    provisioned via ``upgrade_tenant_template`` and a matching ``tenants`` row is
    inserted. Because the fixed spec-1 template revisions predate the AI tables,
    the ``AI_Table_Set`` is then materialized into the schema from the shared
    ``tenant_metadata`` via ``schema_translate_map={None: schema}``.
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
            # Fixed spec-1 template revisions (no AI tables yet)...
            await upgrade_tenant_template(engine, schema)
            # ...then the AI_Table_Set, owned by the shared tenant_metadata.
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


def _context_for(tenant: _Tenant) -> TenantContext:
    """Build a ``TenantContext`` carrying the tenant's id and schema.

    ``user_id`` is a fresh UUID string so the store's identity derivation (which
    parses it as a UUID for the owning ``owner_user_id`` column) succeeds.
    """
    return TenantContext(
        user_id=str(uuid.uuid4()),
        tenant_id=str(tenant.tenant_id),
        schema_name=tenant.schema_name,
        scopes=[],
    )


async def _delete_definition(env: _DbEnv, schema: str, definition_id: uuid.UUID) -> None:
    """Delete the definition inserted for one example (keep the schema clean)."""
    await env.conn.execute(
        f'DELETE FROM "{schema}".ai_automation_definitions WHERE id = $1',
        definition_id,
    )


def _expected_required_scope(action: dict) -> str | None:
    """The ``Operation_Scope`` the action requires, mirroring the engine (Req 7.4)."""
    name = action.get("name")
    if isinstance(name, str) and name in ACTION_SCOPES:
        return ACTION_SCOPES[name]
    return None


# ---------------------------------------------------------------------------
# Generators: arbitrary JSON-serializable trigger/steps and a varied action
# ---------------------------------------------------------------------------

# JSON-safe scalars. Floats are intentionally excluded so JSONB round-trip
# equality is exact and deterministic (the property targets structural equality
# of trigger/steps/action, not float fidelity).
_json_scalars = (
    st.none()
    | st.booleans()
    | st.integers(min_value=-(10**12), max_value=10**12)
    | st.text(max_size=24)
)

# Arbitrary nested JSON structures (object keys are always strings, as in JSON).
_json_values = st.recursive(
    _json_scalars,
    lambda children: (
        st.lists(children, max_size=4)
        | st.dictionaries(st.text(min_size=1, max_size=8), children, max_size=4)
    ),
    max_leaves=12,
)

_triggers = st.dictionaries(st.text(min_size=1, max_size=8), _json_values, max_size=5)
_steps = st.lists(_json_values, max_size=5)

#: The known command action names whose required scope must be recorded (Req 7.4).
_COMMAND_NAMES = sorted(ACTION_SCOPES.keys())


@st.composite
def _actions(draw: st.DrawFn) -> dict:
    """Build a varied terminal action descriptor.

    The action sometimes maps to a command (``"name"`` ∈ ``ACTION_SCOPES``),
    sometimes carries a non-command ``"name"``, and sometimes has no ``"name"``
    at all — exercising both the recorded-scope and the ``None`` branches of the
    engine's scope derivation (Req 7.4). Extra arbitrary JSON fields (never the
    reserved ``"name"`` key) ride along so the action stays a free-form dict.
    """
    extra = draw(
        st.dictionaries(
            st.text(min_size=1, max_size=8).filter(lambda k: k != "name"),
            _json_values,
            max_size=3,
        )
    )
    action = dict(extra)
    name_kind = draw(st.sampled_from(["command", "non_command", "absent"]))
    if name_kind == "command":
        action["name"] = draw(st.sampled_from(_COMMAND_NAMES))
    elif name_kind == "non_command":
        action["name"] = draw(
            st.text(max_size=16).filter(lambda s: s not in ACTION_SCOPES)
        )
    # "absent": leave the action without a "name" key.
    return action


_HEALTH = [HealthCheck.function_scoped_fixture]


# ---------------------------------------------------------------------------
# Property: persisted automation definitions round-trip exactly
# ---------------------------------------------------------------------------


@settings(max_examples=100, deadline=None, suppress_health_check=_HEALTH)
@given(
    name=st.text(max_size=32),
    trigger=_triggers,
    steps=_steps,
    action=_actions(),
)
def test_automation_definition_round_trips_exactly(
    db_env: _DbEnv,
    name: str,
    trigger: dict,
    steps: list,
    action: dict,
) -> None:
    """A persisted definition reads back equal, with the right required_scope.

    Validates Requirements 7.1 (persist trigger/ordered steps/action in scope),
    7.4 (record the command's required Operation_Scope when the action maps to a
    command), and 7.5 (persist-then-read round-trip equality).
    """
    ctx = _context_for(db_env.tenant)
    engine = db_env.engine

    async def _check() -> None:
        definition_id: uuid.UUID | None = None
        try:
            created = await engine.create_automation(
                ctx,
                AutomationDefinitionInput(
                    name=name,
                    trigger=trigger,
                    steps=steps,
                    action=action,
                ),
            )
            definition_id = created.id
            assert definition_id is not None

            # The recorded required_scope is derivable before execution (Req 7.4).
            expected_scope = _expected_required_scope(action)
            assert created.required_scope == expected_scope

            # Persist-then-read round-trip equality (Req 7.1, 7.5).
            read_back = await engine.get_automation(ctx, definition_id)
            assert read_back.id == definition_id
            assert read_back.name == name
            assert read_back.trigger == trigger
            assert read_back.steps == steps  # ordered
            assert read_back.action == action
            assert read_back.required_scope == expected_scope

            # The definition is listed within the acting tenant's scope (Req 7.3).
            listed = await engine.list_automations(ctx)
            match = [d for d in listed if d.id == definition_id]
            assert len(match) == 1
            assert match[0].trigger == trigger
            assert match[0].steps == steps
            assert match[0].action == action
            assert match[0].required_scope == expected_scope
        finally:
            if definition_id is not None:
                await _delete_definition(db_env, db_env.tenant.schema_name, definition_id)

    db_env.run(_check())
