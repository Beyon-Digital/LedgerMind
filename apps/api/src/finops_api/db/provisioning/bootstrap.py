"""Bootstrap_Routine — bring an empty environment to a resolvable seed state.

This module is the single working entry point that ties every persistence
component together — configuration (:mod:`finops_api.db.config`), SQL-safe
identifiers (:mod:`finops_api.db.identifiers`), table metadata
(:mod:`finops_api.db.tables`), the :mod:`~finops_api.db.migration_runner`, the
:mod:`~finops_api.db.provisioning.schema_provisioner`, and the
:mod:`~finops_api.db.connection_resolver` — into one idempotent routine that
initializes an empty data layer for later specs (Requirement 10).

:func:`bootstrap` performs three ordered, idempotent steps:

1. Apply the ``global_catalog`` migration set so the catalog schema, enums, and
   ``tenants`` table exist (Requirement 10.1).
2. Ensure exactly one seed ``STARTUP_POOL`` tenant row exists whose
   ``target_schema_name`` equals ``seed_schema`` — looking the row up *before*
   inserting so a second run never creates a duplicate (Requirements 10.2,
   10.4).
3. Provision that tenant's pool schema and ``tenant_template`` tables through
   :func:`~finops_api.db.provisioning.schema_provisioner.provision_startup_pool_tenant`,
   which is itself a success no-op on a second run (Requirements 10.1, 10.4).

The seed tenants row is created **before** provisioning so that the
provisioner's "mark provisioned" catalog write updates an existing row rather
than racing its creation (the provisioner does not insert the row itself). After
``bootstrap`` completes, the seed tenant is resolvable by
:func:`~finops_api.db.connection_resolver.resolve_connection` using a
``TenantContext`` carrying its ``tenant_id`` and ``schema_name`` (Requirement
10.3): the row is present, its ``tier`` is ``STARTUP_POOL``, and its
``target_schema_name`` is the provisioned schema.
"""

from __future__ import annotations

import uuid
from dataclasses import dataclass
from uuid import UUID

from sqlalchemy import insert, select
from sqlalchemy.ext.asyncio import AsyncEngine

from finops_api.db.config import EngineRegistry
from finops_api.db.identifiers import assert_safe_schema_name
from finops_api.db.migration_runner import upgrade_global_catalog
from finops_api.db.provisioning.schema_provisioner import (
    ProvisionResult,
    provision_startup_pool_tenant,
)
from finops_api.db.tables import tenants

__all__ = [
    "BootstrapResult",
    "bootstrap",
]

#: The human-readable ``tenants.name`` recorded for the seed tenant. Stable
#: across runs so a re-bootstrap recognizes (and reuses) the existing row.
_SEED_TENANT_NAME = "Seed Tenant"

#: The tier the seed tenant is created with — a schema-in-pool ``STARTUP_POOL``
#: tenant, the path :func:`provision_startup_pool_tenant` establishes.
_STARTUP_POOL = "STARTUP_POOL"


@dataclass(frozen=True)
class BootstrapResult:
    """The outcome of a :func:`bootstrap` run.

    A total, immutable description of the seed state after bootstrapping. The
    same ``tenant_id``/``schema_name`` are returned whether the seed tenant was
    freshly created or already present, so callers can resolve the seed tenant
    identically across runs (Requirement 10.3).

    Attributes:
        success: ``True`` iff the catalog was migrated, the seed tenant row is
            present, and its pool schema + template were fully provisioned.
        tenant_id: The seed tenant's ``tenants.id``.
        schema_name: The provisioned pool schema, equal to the seed tenant's
            ``target_schema_name`` (Requirement 10.2).
        created: ``True`` iff this run inserted the seed tenants row; ``False``
            when a prior run had already created it (Requirement 10.4).
        detail: A human-readable description of the successful outcome.
        error: A human-readable description of the failure, or ``None`` on
            success.
    """

    success: bool
    tenant_id: UUID | None
    schema_name: str
    created: bool = False
    detail: str | None = None
    error: str | None = None


async def _find_seed_tenant_id(
    catalog: AsyncEngine, *, schema_name: str
) -> UUID | None:
    """Return the existing seed tenant's id, or ``None`` if absent.

    Looks the seed row up by ``target_schema_name`` — the stable key the seed
    tenant is identified by — so a second bootstrap run recognizes the row a
    prior run created and never inserts a duplicate (Requirement 10.4).

    Args:
        catalog: The ``Global_Catalog`` engine holding the ``tenants`` table.
        schema_name: The seed schema name to match against
            ``tenants.target_schema_name``.

    Returns:
        The matching ``tenants.id``, or ``None`` when no seed row exists yet.
    """
    query = select(tenants.c.id).where(
        tenants.c.target_schema_name == schema_name
    )
    async with catalog.connect() as connection:
        result = await connection.execute(query)
        return result.scalar_one_or_none()


async def _insert_seed_tenant(
    catalog: AsyncEngine, *, schema_name: str
) -> UUID:
    """Insert the seed ``STARTUP_POOL`` tenant row and return its id.

    Generates the tenant id in-process so the inserted row's identity is known
    without a round-trip read, and records ``target_schema_name = schema_name``
    so the row matches the schema that will be provisioned (Requirement 10.2).
    ``db_connection_string`` is left NULL (the column default), keeping the
    tenant routed to the shared pool.

    Args:
        catalog: The ``Global_Catalog`` engine holding the ``tenants`` table.
        schema_name: The seed schema name to record as the tenant's
            ``target_schema_name``.

    Returns:
        The generated ``tenants.id`` of the newly inserted seed row.
    """
    tenant_id = uuid.uuid4()
    async with catalog.begin() as connection:
        await connection.execute(
            insert(tenants).values(
                id=tenant_id,
                name=_SEED_TENANT_NAME,
                tier=_STARTUP_POOL,
                target_schema_name=schema_name,
            )
        )
    return tenant_id


async def bootstrap(
    registry: EngineRegistry, *, seed_schema: str = "tenant_seed"
) -> BootstrapResult:
    """Initialize an empty data layer to a working, resolvable seed state.

    Idempotent end-to-end (Requirement 10.4): applies the ``global_catalog``
    migrations, ensures a single seed ``STARTUP_POOL`` tenant row whose
    ``target_schema_name`` equals ``seed_schema``, then provisions that tenant's
    pool schema and ``tenant_template`` tables. The seed row is inserted (only
    when absent) **before** provisioning so the provisioner's catalog write
    updates an existing row; a second run finds the row, skips the insert, and
    the provisioner is a success no-op, so no duplicate rows or schemas are
    created.

    Args:
        registry: The engine registry supplying the ``global_catalog_engine``
            and ``tenant_pool_engine``.
        seed_schema: The seed tenant's pool schema name; must be SQL-safe.
            Defaults to ``"tenant_seed"``.

    Returns:
        A :class:`BootstrapResult`. On success it carries the seed tenant's
        ``tenant_id`` and ``schema_name`` (the resolvable seed state, Requirement
        10.3) and ``created`` indicating whether this run inserted the row.
    """
    # Validate the seed schema at the single injection gate before any DDL/DML
    # interpolates or routes it.
    try:
        safe_schema = assert_safe_schema_name(seed_schema)
    except ValueError as exc:
        return BootstrapResult(
            success=False,
            tenant_id=None,
            schema_name=seed_schema,
            error=f"invalid seed schema name: {exc}",
        )

    catalog = registry.global_catalog_engine

    # Step 1 — bring the catalog to head (no-op when already applied).
    try:
        await upgrade_global_catalog(catalog)
    except Exception as exc:  # noqa: BLE001 — report any failure as a result.
        return BootstrapResult(
            success=False,
            tenant_id=None,
            schema_name=safe_schema,
            error=f"global_catalog migration failed: {exc}",
        )

    # Step 2 — ensure exactly one seed tenant row. Look up by the stable schema
    # key BEFORE inserting so a second run reuses the existing row (Req 10.4).
    try:
        existing_id = await _find_seed_tenant_id(catalog, schema_name=safe_schema)
        if existing_id is None:
            tenant_id = await _insert_seed_tenant(catalog, schema_name=safe_schema)
            created = True
        else:
            tenant_id = existing_id
            created = False
    except Exception as exc:  # noqa: BLE001 — report any failure as a result.
        return BootstrapResult(
            success=False,
            tenant_id=None,
            schema_name=safe_schema,
            error=f"seed tenant row creation failed: {exc}",
        )

    # Step 3 — provision the seed schema + template (idempotent). The seed row
    # now exists, so the provisioner's "mark provisioned" write updates it.
    provision: ProvisionResult = await provision_startup_pool_tenant(
        registry,
        catalog,
        tenant_id=tenant_id,
        schema_name=safe_schema,
    )
    if not provision.success:
        return BootstrapResult(
            success=False,
            tenant_id=tenant_id,
            schema_name=safe_schema,
            created=created,
            error=f"seed tenant provisioning failed: {provision.error}",
        )

    return BootstrapResult(
        success=True,
        tenant_id=tenant_id,
        schema_name=safe_schema,
        created=created,
        detail=(
            f"bootstrapped seed tenant {tenant_id} into schema "
            f"{safe_schema!r} (created={created})"
        ),
    )
