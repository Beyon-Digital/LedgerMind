"""Tenant storage provisioning — the control plane that creates tenant storage.

The ``Schema_Provisioner`` creates a tenant's storage location and applies the
``Tenant_Schema_Template`` into it. Two paths are keyed by ``Tenant_Tier``:

* :func:`provision_startup_pool_tenant` — a ``STARTUP_POOL`` tenant gets a named
  schema inside the shared ``Tenant_Storage_Pool``; its
  ``tenants.db_connection_string`` stays NULL and it routes to the pool
  (Requirements 6.1, 6.2, 6.3, 6.5).
* ``provision_enterprise_silo_tenant`` — an ``ENTERPRISE_SILO`` tenant gets a
  dedicated database (added by task 8.2; Requirements 7.1, 7.2).

Both paths share the same outcome type, :class:`ProvisionResult`, and the same
ordering discipline: the storage location and template are fully established
**before** any catalog write marks the tenant provisioned, and a partial failure
leaves the tenant *not* marked provisioned (Requirement 6.5). Re-invoking a fully
provisioned target is a success no-op (Requirements 6.4, 9.4) because every step
is idempotent: ``CREATE SCHEMA IF NOT EXISTS`` and an Alembic ``upgrade head``
that applies only pending revisions.
"""

from __future__ import annotations

from dataclasses import dataclass
from uuid import UUID

from sqlalchemy import text, update
from sqlalchemy.engine import make_url
from sqlalchemy.exc import ArgumentError
from sqlalchemy.ext.asyncio import AsyncEngine, create_async_engine

from finops_api.db.config import EngineRegistry
from finops_api.db.identifiers import assert_safe_schema_name
from finops_api.db.migration_runner import upgrade_tenant_template
from finops_api.db.tables import tenants

__all__ = [
    "ProvisionResult",
    "provision_startup_pool_tenant",
    "provision_enterprise_silo_tenant",
]


@dataclass(frozen=True)
class ProvisionResult:
    """The outcome of a provisioning attempt.

    A total, immutable description of what happened, returned by every
    provisioning function so callers never have to distinguish "raised" from
    "failed". On success the storage location exists, the template is at head,
    and the catalog row has been marked provisioned; on failure no
    provisioned-marking has occurred (Requirement 6.5).

    Attributes:
        success: ``True`` iff the tenant's storage was fully established **and**
            the catalog row was marked provisioned.
        tenant_id: The tenant this result concerns.
        schema_name: The pool schema name for a ``STARTUP_POOL`` tenant, or
            ``None`` for paths that do not target a named schema.
        detail: A human-readable description of the successful outcome (e.g.
            whether the schema was freshly created or already present).
        error: A human-readable description of the failure, or ``None`` on
            success. Mutually exclusive with ``detail`` in practice.
    """

    success: bool
    tenant_id: UUID
    schema_name: str | None = None
    detail: str | None = None
    error: str | None = None


async def _mark_startup_pool_provisioned(
    catalog: AsyncEngine, *, tenant_id: UUID, schema_name: str
) -> None:
    """Mark a ``STARTUP_POOL`` tenant provisioned in the ``Global_Catalog``.

    This is the **only** catalog write of the startup path and runs strictly
    after the schema and template are fully established. It records the tenant's
    ``target_schema_name`` and leaves ``db_connection_string`` NULL so the
    ``Connection_Resolver`` routes the tenant to the shared pool (Requirement
    6.3). The update is idempotent — re-running writes the same values — so a
    re-invocation on an already-provisioned tenant is a success no-op.

    Args:
        catalog: The ``Global_Catalog`` engine holding the ``tenants`` table.
        tenant_id: The tenant whose row is marked provisioned.
        schema_name: The validated pool schema name to record.
    """
    async with catalog.begin() as connection:
        await connection.execute(
            update(tenants)
            .where(tenants.c.id == tenant_id)
            .values(target_schema_name=schema_name, db_connection_string=None)
        )


async def provision_startup_pool_tenant(
    registry: EngineRegistry,
    catalog: AsyncEngine,
    *,
    tenant_id: UUID,
    schema_name: str,
) -> ProvisionResult:
    """Provision a ``STARTUP_POOL`` tenant into a named pool schema.

    Establishes the tenant's storage in three ordered, idempotent steps and only
    then marks the tenant provisioned:

    1. Validate ``schema_name`` through :func:`assert_safe_schema_name` — the
       single SQL-safe gate before any identifier is interpolated (Requirement
       6.1).
    2. ``CREATE SCHEMA IF NOT EXISTS`` in the shared ``Tenant_Storage_Pool`` and
       apply the ``tenant_template`` migration set to head into that schema, so
       it ends containing ``events``, ``chart_of_accounts``,
       ``projected_ledger_entries``, and ``bridge_messages`` with their
       constraints, indexes, and the append-only trigger (Requirements 6.1, 6.2).
    3. **Only after** the template fully applies, mark the tenant provisioned in
       the catalog with ``db_connection_string`` left NULL (Requirements 6.3,
       6.5).

    If any step before the catalog write fails, the function returns a failed
    :class:`ProvisionResult` and does **not** mark the tenant provisioned
    (Requirement 6.5); the partially-created schema can be completed by simply
    re-invoking, since every step is idempotent. Re-invocation against an
    already-provisioned schema is a success no-op leaving the schema and its
    tables unchanged (Requirements 6.4, 9.4).

    Args:
        registry: The engine registry supplying ``tenant_pool_engine``.
        catalog: The ``Global_Catalog`` engine used to mark the tenant
            provisioned.
        tenant_id: The tenant being provisioned (its ``tenants`` row is created
            by the caller/bootstrap).
        schema_name: The destination pool schema name; must be SQL-safe.

    Returns:
        A :class:`ProvisionResult` describing the outcome. ``success`` is
        ``True`` only when the schema, template, and catalog mark all completed.
    """
    # Step 1 — validate at the single injection gate before touching any SQL.
    try:
        safe_schema = assert_safe_schema_name(schema_name)
    except ValueError as exc:
        return ProvisionResult(
            success=False,
            tenant_id=tenant_id,
            schema_name=schema_name,
            error=f"invalid schema name: {exc}",
        )

    pool_engine = registry.tenant_pool_engine

    # Step 2 — establish storage. CREATE SCHEMA IF NOT EXISTS and the template
    # upgrade are both idempotent, so this block is safe to re-run. Any failure
    # here is reported without ever reaching the catalog write below, so the
    # tenant is never marked provisioned on partial failure (Requirement 6.5).
    try:
        # safe_schema passed assert_safe_schema_name, so this interpolation
        # carries no injection vector; IF NOT EXISTS keeps it a no-op when the
        # schema already exists.
        async with pool_engine.begin() as connection:
            await connection.execute(
                text(f"CREATE SCHEMA IF NOT EXISTS {safe_schema}")
            )

        # Applies only pending revisions in predecessor order; a no-op at head.
        await upgrade_tenant_template(pool_engine, safe_schema)
    except Exception as exc:  # noqa: BLE001 — report any failure as a result.
        return ProvisionResult(
            success=False,
            tenant_id=tenant_id,
            schema_name=safe_schema,
            error=f"template application failed: {exc}",
        )

    # Step 3 — only now, after the template fully applied, mark provisioned.
    try:
        await _mark_startup_pool_provisioned(
            catalog, tenant_id=tenant_id, schema_name=safe_schema
        )
    except Exception as exc:  # noqa: BLE001 — report any failure as a result.
        return ProvisionResult(
            success=False,
            tenant_id=tenant_id,
            schema_name=safe_schema,
            error=f"failed to mark tenant provisioned: {exc}",
        )

    return ProvisionResult(
        success=True,
        tenant_id=tenant_id,
        schema_name=safe_schema,
        detail=f"startup-pool tenant provisioned into schema {safe_schema!r}",
    )


#: The fixed schema into which the ``tenant_template`` set is applied inside a
#: silo's dedicated database. A silo owns its whole database, so its tenant
#: tables live in the conventional ``public`` schema.
_SILO_SCHEMA = "public"


async def _record_silo_connection_string(
    catalog: AsyncEngine, *, tenant_id: UUID, silo_dsn: str
) -> None:
    """Record an ``ENTERPRISE_SILO`` tenant's DSN in the ``Global_Catalog``.

    This is the **only** catalog write of the silo path and runs strictly after
    the dedicated database exists and its ``tenant_template`` is at head. Writing
    ``db_connection_string`` is what makes the tenant route to its silo: the
    ``Connection_Resolver`` treats a non-empty DSN as the silo target and a
    null/empty DSN on a silo tenant as a misconfiguration (Requirements 7.2,
    7.3). The update is idempotent — re-running writes the same DSN — so a
    re-invocation on an already-provisioned silo is a success no-op (Requirement
    7.4).

    Args:
        catalog: The ``Global_Catalog`` engine holding the ``tenants`` table.
        tenant_id: The tenant whose row records the silo DSN.
        silo_dsn: The dedicated database's async DSN to record.
    """
    async with catalog.begin() as connection:
        await connection.execute(
            update(tenants)
            .where(tenants.c.id == tenant_id)
            .values(db_connection_string=silo_dsn)
        )


async def provision_enterprise_silo_tenant(
    registry: EngineRegistry,
    catalog: AsyncEngine,
    *,
    tenant_id: UUID,
    silo_dsn: str,
    admin_dsn: str,
) -> ProvisionResult:
    """Provision an ``ENTERPRISE_SILO`` tenant into a dedicated database.

    Establishes the tenant's storage in three ordered, idempotent steps and only
    then records the silo DSN:

    1. Derive the target database name from ``silo_dsn`` and validate it through
       :func:`assert_safe_schema_name` — the single SQL-safe gate before the
       name is interpolated into a ``CREATE DATABASE`` (Requirement 7.1). Then,
       over a **dedicated autocommit admin connection** built from ``admin_dsn``
       (a ``CREATEDB`` role), ``CREATE DATABASE`` the silo **only if** it is not
       already present — ``CREATE DATABASE`` has no ``IF NOT EXISTS`` and cannot
       run inside a transaction block, so the connection runs in
       ``AUTOCOMMIT`` and the existence check keeps the step idempotent.
    2. Apply the ``tenant_template`` migration set to head into the new
       database's ``public`` schema via
       :func:`upgrade_tenant_template`, so it ends containing ``events``,
       ``chart_of_accounts``, ``projected_ledger_entries``, and
       ``bridge_messages`` with their constraints, indexes, and the append-only
       trigger (Requirements 7.1, 7.2). This is a no-op when already at head.
    3. **Only after** the template fully applies, record
       ``tenants.db_connection_string = silo_dsn`` in the catalog (Requirement
       7.2).

    If any step before the catalog write fails, the function returns a failed
    :class:`ProvisionResult` and does **not** record the DSN, so the tenant is
    never routed to a half-built silo; the partially-created database can be
    completed by simply re-invoking, since every step is idempotent. Re-invoking
    against an already-provisioned silo (database present, template at head, DSN
    recorded) is a success no-op leaving the database and its tables unchanged
    (Requirements 7.4, 9.4).

    Args:
        registry: The engine registry whose :meth:`EngineRegistry.silo_engine`
            supplies the cached async engine for ``silo_dsn``.
        catalog: The ``Global_Catalog`` engine used to record the silo DSN.
        tenant_id: The tenant being provisioned (its ``tenants`` row, with
            ``tier = ENTERPRISE_SILO``, is created by the caller/bootstrap).
        silo_dsn: The dedicated database's async DSN
            (``postgresql+asyncpg://.../<dbname>``); its database component names
            the database to create and is the value recorded on success.
        admin_dsn: An async DSN for a ``CREATEDB`` role connected to a
            maintenance database (e.g. ``postgres``); used solely for the
            autocommit ``CREATE DATABASE``.

    Returns:
        A :class:`ProvisionResult` describing the outcome. ``success`` is
        ``True`` only when the database, template, and DSN write all completed.
    """
    # Step 1a — derive and validate the target database name at the single
    # injection gate before any SQL touches it.
    try:
        silo_url = make_url(silo_dsn)
    except (ArgumentError, ValueError) as exc:
        return ProvisionResult(
            success=False,
            tenant_id=tenant_id,
            error=f"invalid silo_dsn: {exc}",
        )

    db_name = silo_url.database
    if not db_name:
        return ProvisionResult(
            success=False,
            tenant_id=tenant_id,
            error="silo_dsn does not name a target database",
        )

    try:
        safe_db = assert_safe_schema_name(db_name)
    except ValueError as exc:
        return ProvisionResult(
            success=False,
            tenant_id=tenant_id,
            error=f"invalid silo database name: {exc}",
        )

    # Step 1b — CREATE DATABASE over a dedicated autocommit admin connection.
    # CREATE DATABASE cannot run inside a transaction block, so the admin engine
    # runs in AUTOCOMMIT; it has no IF NOT EXISTS, so we check pg_database first
    # to stay idempotent. The admin engine is dedicated to this step and disposed
    # immediately — it is never the silo engine that serves tenant traffic.
    admin_engine = create_async_engine(
        admin_dsn, echo=False, isolation_level="AUTOCOMMIT"
    )
    try:
        async with admin_engine.connect() as admin_connection:
            already_exists = await admin_connection.scalar(
                text("SELECT 1 FROM pg_database WHERE datname = :name"),
                {"name": safe_db},
            )
            if not already_exists:
                # safe_db passed assert_safe_schema_name, so this interpolation
                # carries no injection vector; the existence check above keeps
                # the create idempotent in lieu of an IF NOT EXISTS clause.
                await admin_connection.execute(text(f"CREATE DATABASE {safe_db}"))
    except Exception as exc:  # noqa: BLE001 — report any failure as a result.
        return ProvisionResult(
            success=False,
            tenant_id=tenant_id,
            error=f"failed to create silo database {safe_db!r}: {exc}",
        )
    finally:
        await admin_engine.dispose()

    # Step 2 — apply the template into the silo's public schema. The upgrade is a
    # no-op at head, so this block is safe to re-run. Any failure here is reported
    # without ever reaching the catalog write below, so the DSN is never recorded
    # for a half-built silo (Requirement 7.2).
    try:
        silo_engine = registry.silo_engine(silo_dsn)
        await upgrade_tenant_template(silo_engine, _SILO_SCHEMA)
    except Exception as exc:  # noqa: BLE001 — report any failure as a result.
        return ProvisionResult(
            success=False,
            tenant_id=tenant_id,
            error=f"template application failed: {exc}",
        )

    # Step 3 — only now, after the template fully applied, record the silo DSN so
    # the resolver routes the tenant to its dedicated database.
    try:
        await _record_silo_connection_string(
            catalog, tenant_id=tenant_id, silo_dsn=silo_dsn
        )
    except Exception as exc:  # noqa: BLE001 — report any failure as a result.
        return ProvisionResult(
            success=False,
            tenant_id=tenant_id,
            error=f"failed to record silo connection string: {exc}",
        )

    return ProvisionResult(
        success=True,
        tenant_id=tenant_id,
        detail=f"enterprise-silo tenant provisioned into database {safe_db!r}",
    )
