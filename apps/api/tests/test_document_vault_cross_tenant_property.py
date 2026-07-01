"""DB-backed property test for cross-tenant document ownership denial.

# Feature: api-graphql-and-realtime, Property 8: Cross-tenant document ownership denial

**Property:** for any tenant and any ``documentId`` absent from that tenant's own
``Document_Registry`` scope — including documents owned by *another* tenant —
:func:`finops_api.vault.document_vault.resolve_private_document_url` raises an
``Authorization_Error`` (a :class:`graphql.GraphQLError` with ``code = "FORBIDDEN"``)
and mints **no** ``SAS_Token`` or URL:

    ∀ document_id ∉ registry_scope(tenant_A):
        resolve_private_document_url(..., document_id) raises FORBIDDEN
        and the SAS generator / blob-service client are never invoked.

Two tenants (A and B) are seeded into the read-only ``Document_Registry`` (the
``tenant_documents`` table) inside an ephemeral PostgreSQL stood up via
Testcontainers. Each tenant lives in its own ``STARTUP_POOL`` schema with a
matching ``global_catalog.tenants`` row, so ``resolve_connection`` routes a
request for tenant A only into A's schema. The property drives tenant A's
``resolve_private_document_url`` over ``document_id``s that are absent from A's
scope — freshly generated UUIDs *and* the concrete ids owned by tenant B — and
asserts each one is denied with no SAS minted.

To prove *no SAS is minted* on the denial path, the call is given a spy
``sas_generator`` and a spy ``blob_service_client`` that fail loudly if invoked;
denial occurs at the ownership lookup, before any SAS machinery runs, so neither
spy is ever called.

The DB fixture mirrors the repo's established DB-backed pattern
(``test_db_command_gate_scope_routing_property.py``): one container for the
module, ``upgrade_global_catalog`` once, two ``STARTUP_POOL`` tenant schemas each
with a matching catalog row, and the ``tenant_documents`` table materialized into
each schema from the shared ``_vault_metadata`` via ``schema_translate_map`` (this
spec authors no DDL). If Docker is unavailable the test skips cleanly.

**Validates: Requirements 6.2, 6.7**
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
from typing import Any

import pytest
from graphql import GraphQLError
from hypothesis import HealthCheck, assume, given, settings
from hypothesis import strategies as st
from sqlalchemy.ext.asyncio import create_async_engine

from finops_api.auth import TenantContext
from finops_api.db.config import EngineRegistry
from finops_api.db.migration_runner import upgrade_global_catalog
from finops_api.vault.document_vault import (
    VaultSettings,
    resolve_private_document_url,
    tenant_documents,
)

# Testcontainers + Docker are optional in constrained environments; skip cleanly
# when either the package or a running Docker daemon is absent.
testcontainers_postgres = pytest.importorskip(
    "testcontainers.postgres",
    reason="testcontainers[postgres] is required for the DB-backed property test",
)
PostgresContainer = testcontainers_postgres.PostgresContainer

import asyncpg  # noqa: E402  (imported after the optional-dependency guard above)

#: Number of documents seeded into each tenant's registry scope.
_DOCS_PER_TENANT = 4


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
# Spies that prove the SAS machinery is never touched on the denial path
# ---------------------------------------------------------------------------


class _ForbiddenSasGenerator:
    """A ``generate_blob_sas`` stand-in that fails if the denial path ever mints."""

    def __init__(self) -> None:
        self.calls = 0

    def __call__(self, **kwargs: Any) -> str:  # pragma: no cover - must never run
        self.calls += 1
        raise AssertionError(
            "sas_generator must never be invoked when ownership is denied"
        )


class _ForbiddenBlobServiceClient:
    """A ``BlobServiceClient`` stand-in that fails if a delegation key is sought."""

    def __init__(self) -> None:
        self.calls = 0

    def get_user_delegation_key(self, **kwargs: Any) -> Any:  # pragma: no cover
        self.calls += 1
        raise AssertionError(
            "blob_service_client must never be invoked when ownership is denied"
        )


# ---------------------------------------------------------------------------
# Module fixture: one container, catalog + two seeded tenant registries
# ---------------------------------------------------------------------------


@dataclass(frozen=True)
class _Tenant:
    """A provisioned STARTUP_POOL tenant: its catalog id, schema, and doc ids."""

    tenant_id: uuid.UUID
    schema_name: str
    document_ids: tuple[uuid.UUID, ...]


class _DbEnv:
    """A reusable event loop + engines + the two seeded tenants."""

    def __init__(
        self,
        loop: asyncio.AbstractEventLoop,
        registry: EngineRegistry,
        catalog_engine,
        tenant_a: _Tenant,
        tenant_b: _Tenant,
    ) -> None:
        self.loop = loop
        self.registry = registry
        self.catalog_engine = catalog_engine
        self.tenant_a = tenant_a
        self.tenant_b = tenant_b

    def run(self, coro) -> object:
        """Drive ``coro`` to completion on the persistent loop."""
        return self.loop.run_until_complete(coro)


@pytest.fixture(scope="module")
def db_env() -> Iterator[_DbEnv]:
    """Start PostgreSQL once, seed two tenant registries, yield the env."""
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

        async def _create_registry_table(schema: str) -> None:
            """Materialize ``tenant_documents`` into ``schema`` (spec owns no DDL)."""
            async with engine.connect() as connection:
                connection = await connection.execution_options(
                    schema_translate_map={None: schema}
                )
                await connection.run_sync(
                    lambda sync_conn: tenant_documents.metadata.create_all(
                        sync_conn,
                        tables=[tenant_documents],
                        checkfirst=True,
                    )
                )
                await connection.commit()

        async def _setup() -> tuple[_Tenant, _Tenant]:
            await upgrade_global_catalog(engine)

            conn = await asyncpg.connect(raw_dsn)
            try:
                tenants: list[_Tenant] = []
                for _ in range(2):
                    schema = f"t_{uuid.uuid4().hex}"[:63]
                    # The schema must exist before tenant_documents is created in it.
                    await conn.execute(f'CREATE SCHEMA "{schema}"')
                    await _create_registry_table(schema)

                    doc_ids = tuple(uuid.uuid4() for _ in range(_DOCS_PER_TENANT))
                    for i, doc_id in enumerate(doc_ids):
                        await conn.execute(
                            f'INSERT INTO "{schema}".tenant_documents '
                            "(document_id, blob_container, blob_path) "
                            "VALUES ($1, $2, $3)",
                            doc_id,
                            f"container-{schema[:8]}",
                            f"path/doc-{i}.pdf",
                        )

                    tenant_id = uuid.uuid4()
                    await conn.execute(
                        "INSERT INTO global_catalog.tenants "
                        "(id, name, target_schema_name) VALUES ($1, $2, $3)",
                        tenant_id,
                        f"tenant-{tenant_id.hex[:8]}",
                        schema,
                    )
                    tenants.append(
                        _Tenant(
                            tenant_id=tenant_id,
                            schema_name=schema,
                            document_ids=doc_ids,
                        )
                    )
            finally:
                await conn.close()
            return tenants[0], tenants[1]

        tenant_a, tenant_b = loop.run_until_complete(_setup())
        env = _DbEnv(loop, registry, engine, tenant_a, tenant_b)
        try:
            yield env
        finally:
            loop.run_until_complete(engine.dispose())
            loop.close()


def _context_for(tenant: _Tenant) -> TenantContext:
    """Build an authorized ``TenantContext`` for ``tenant`` (ledger:read scope)."""
    return TenantContext(
        user_id=str(uuid.uuid4()),
        tenant_id=str(tenant.tenant_id),
        schema_name=tenant.schema_name,
        scopes=["ledger:read"],
    )


# ---------------------------------------------------------------------------
# Property 8: cross-tenant / absent document ids are denied with no SAS minted
# ---------------------------------------------------------------------------

_HEALTH = [HealthCheck.function_scoped_fixture]


@settings(max_examples=120, deadline=None, suppress_health_check=_HEALTH)
@given(
    random_id=st.uuids(),
    use_tenant_b_doc=st.booleans(),
    b_index=st.integers(min_value=0, max_value=_DOCS_PER_TENANT - 1),
)
def test_cross_tenant_document_ownership_is_denied(
    db_env: _DbEnv,
    random_id: uuid.UUID,
    use_tenant_b_doc: bool,
    b_index: int,
) -> None:
    """∀ doc id absent from A's scope: FORBIDDEN and no SAS minted (Req 6.2, 6.7).

    **Validates: Requirements 6.2, 6.7**
    """
    tenant_a = db_env.tenant_a
    tenant_b = db_env.tenant_b

    # Pick a document_id that is NOT in tenant A's own registry scope: either a
    # document owned by tenant B (a real cross-tenant id) or a freshly generated
    # UUID. The generated UUID is guaranteed (via ``assume``) not to collide with
    # any id A actually owns.
    if use_tenant_b_doc:
        document_id = tenant_b.document_ids[b_index]
    else:
        document_id = random_id
        assume(document_id not in tenant_a.document_ids)
        assume(document_id not in tenant_b.document_ids)

    ctx = _context_for(tenant_a)
    sas_spy = _ForbiddenSasGenerator()
    blob_spy = _ForbiddenBlobServiceClient()

    async def _check() -> None:
        with pytest.raises(GraphQLError) as exc_info:
            await resolve_private_document_url(
                db_env.registry,
                db_env.catalog_engine,
                ctx,
                document_id,
                sas_generator=sas_spy,
                blob_service_client=blob_spy,
            )

        # Authorization_Error carries the FORBIDDEN code (Req 6.2).
        assert exc_info.value.extensions.get("code") == "FORBIDDEN"
        # No SAS or URL was minted: neither spy was ever invoked (Req 6.2, 6.7).
        assert sas_spy.calls == 0
        assert blob_spy.calls == 0

    db_env.run(_check())


def test_owned_document_is_authorized_as_a_control(db_env: _DbEnv) -> None:
    """Control: a document A *does* own resolves successfully (no false denial).

    This guards against a vacuous property — a resolver that denied *everything*
    would also pass the denial property. Tenant A requesting its own document
    must succeed, minting a SAS via the injected spies.
    """
    tenant_a = db_env.tenant_a
    ctx = _context_for(tenant_a)
    owned_id = tenant_a.document_ids[0]

    def _fake_sas(**kwargs: Any) -> str:
        return "sv=fake&sig=token"

    class _FakeBlobClient:
        def get_user_delegation_key(self, **kwargs: Any) -> Any:
            return object()

    async def _check() -> None:
        result = await resolve_private_document_url(
            db_env.registry,
            db_env.catalog_engine,
            ctx,
            owned_id,
            settings=VaultSettings(
                account_name="acct",
                account_url="https://acct.blob.core.windows.net",
                account_key=None,
            ),
            blob_service_client=_FakeBlobClient(),
            sas_generator=_fake_sas,
        )
        assert result.document_id == str(owned_id)
        assert "sv=fake&sig=token" in result.authorized_url

    db_env.run(_check())
