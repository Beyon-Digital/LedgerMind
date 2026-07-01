"""Tier-driven tenant connection routing (the data-plane isolation boundary).

Given a validated :class:`~finops_api.auth.TenantContext`, the
``Connection_Resolver`` looks up the tenant's row in the ``Global_Catalog`` and
yields an :class:`~sqlalchemy.ext.asyncio.AsyncConnection` scoped to exactly
that tenant's storage — or raises. It is the data-plane counterpart to the
perimeter BOLA guard in :mod:`finops_api.auth`: a request authorized for tenant
A can never be steered to tenant B's schema or database.

Routing is a pure function of the **stored** tenant row (its ``tier`` and
routing fields) and ``ctx.tenant_id``. No other client-supplied value on the
context influences the target (Requirement 8.5).

The two tiers route as follows:

* ``STARTUP_POOL`` — a connection from the shared ``tenant_pool_engine`` with
  ``schema_translate_map = {None: target_schema_name}`` so unqualified template
  table names resolve into that tenant's schema and no other. The schema name
  passes through :func:`~finops_api.db.identifiers.assert_safe_schema_name`
  before it reaches the translate map (Requirements 8.1, 8.3, 8.6).
* ``ENTERPRISE_SILO`` — a connection from the cached per-DSN silo engine for the
  tenant's ``db_connection_string``. A null/empty DSN raises
  :class:`~finops_api.db.errors.SiloRoutingError` and never falls back to the
  shared pool (Requirements 7.3, 8.2).

An unknown ``tenant_id`` raises
:class:`~finops_api.db.errors.TenantResolutionError` and yields no connection
(Requirement 8.4).
"""

from __future__ import annotations

import uuid
from contextlib import asynccontextmanager
from dataclasses import dataclass
from typing import AsyncIterator

from sqlalchemy import select
from sqlalchemy.ext.asyncio import AsyncConnection, AsyncEngine

from finops_api.auth import TenantContext
from finops_api.db.config import EngineRegistry
from finops_api.db.errors import SiloRoutingError, TenantResolutionError
from finops_api.db.identifiers import assert_safe_schema_name
from finops_api.db.tables import tenants

__all__ = [
    "ResolvedConnection",
    "resolve_connection",
]

#: The tier label routing a tenant to the shared ``Tenant_Storage_Pool``.
_STARTUP_POOL = "STARTUP_POOL"
#: The tier label routing a tenant to a dedicated silo database.
_ENTERPRISE_SILO = "ENTERPRISE_SILO"


@dataclass(frozen=True)
class ResolvedConnection:
    """The resolved routing target for a tenant.

    A pure description of *where* a tenant's connection lives, decoupled from the
    act of opening one. ``engine`` is the async engine to connect through and
    ``schema_name`` is the schema unqualified template names resolve into via a
    ``schema_translate_map``; it is set for ``STARTUP_POOL`` tenants and ``None``
    for ``ENTERPRISE_SILO`` tenants (whose template tables live in the silo's
    ``public`` schema).

    Attributes:
        engine: The async engine bound to the tenant's storage — the shared
            ``tenant_pool_engine`` for ``STARTUP_POOL`` or the cached silo engine
            for ``ENTERPRISE_SILO``.
        schema_name: The validated target schema for ``STARTUP_POOL`` tenants,
            or ``None`` for silo tenants.
    """

    engine: AsyncEngine
    schema_name: str | None


def _coerce_tenant_id(tenant_id: object) -> uuid.UUID | None:
    """Return ``tenant_id`` as a :class:`uuid.UUID`, or ``None`` if not one.

    The catalog ``tenants.id`` column is a UUID; a context carrying a malformed
    or non-UUID ``tenant_id`` cannot match any row, so it is treated exactly like
    an unknown tenant rather than raising a type error.

    Args:
        tenant_id: The context-supplied tenant identifier (typically a string).

    Returns:
        The parsed :class:`uuid.UUID`, or ``None`` when the value is not a valid
        UUID.
    """
    if isinstance(tenant_id, uuid.UUID):
        return tenant_id
    if isinstance(tenant_id, str):
        try:
            return uuid.UUID(tenant_id)
        except ValueError:
            return None
    return None


async def _resolve_target(
    registry: EngineRegistry, catalog: AsyncEngine, ctx: TenantContext
) -> ResolvedConnection:
    """Compute the routing target for ``ctx`` from the stored tenant row.

    Looks up the ``tenants`` row by ``ctx.tenant_id`` in the ``Global_Catalog``
    and derives the target **solely** from that row's ``tier`` and routing
    fields plus ``ctx.tenant_id`` — no other context field is consulted
    (Requirement 8.5).

    Args:
        registry: The engine registry supplying the pool and silo engines.
        catalog: The ``Global_Catalog`` engine to read the tenant row from.
        ctx: The validated tenant context whose ``tenant_id`` selects the row.

    Returns:
        The :class:`ResolvedConnection` describing the tenant's storage.

    Raises:
        TenantResolutionError: If no ``tenants`` row matches ``ctx.tenant_id``.
        SiloRoutingError: If an ``ENTERPRISE_SILO`` tenant has a null/empty
            ``db_connection_string``.
        ValueError: If a ``STARTUP_POOL`` tenant's ``target_schema_name`` is not
            a SQL-safe identifier.
    """
    tenant_uuid = _coerce_tenant_id(ctx.tenant_id)
    if tenant_uuid is None:
        # A non-UUID id can match no catalog row — indistinguishable from an
        # unknown tenant, so surface the same resolution failure.
        raise TenantResolutionError(ctx.tenant_id)

    query = select(
        tenants.c.tier,
        tenants.c.db_connection_string,
        tenants.c.target_schema_name,
    ).where(tenants.c.id == tenant_uuid)

    async with catalog.connect() as catalog_connection:
        result = await catalog_connection.execute(query)
        row = result.one_or_none()

    if row is None:
        raise TenantResolutionError(ctx.tenant_id)

    tier = row.tier
    db_connection_string = row.db_connection_string
    target_schema_name = row.target_schema_name

    if tier == _ENTERPRISE_SILO:
        # A misconfigured silo must refuse to fall back to the shared pool.
        if not db_connection_string:
            raise SiloRoutingError(ctx.tenant_id)
        return ResolvedConnection(
            engine=registry.silo_engine(db_connection_string),
            schema_name=None,
        )

    # STARTUP_POOL (the schema-bound default): validate the schema name at the
    # single injection gate before it can reach the schema_translate_map.
    safe_schema_name = assert_safe_schema_name(target_schema_name)
    return ResolvedConnection(
        engine=registry.tenant_pool_engine,
        schema_name=safe_schema_name,
    )


@asynccontextmanager
async def resolve_connection(
    registry: EngineRegistry, catalog: AsyncEngine, ctx: TenantContext
) -> AsyncIterator[AsyncConnection]:
    """Yield an :class:`AsyncConnection` scoped to ``ctx``'s tenant, or raise.

    Resolves the tenant's routing target from the ``Global_Catalog`` (see
    :func:`_resolve_target`) and opens a connection scoped to exactly that
    tenant's storage. For ``STARTUP_POOL`` tenants the yielded connection carries
    ``schema_translate_map = {None: target_schema_name}`` so unqualified template
    names resolve into that schema and no other; for ``ENTERPRISE_SILO`` tenants
    it connects through the cached silo engine.

    The connection (and its underlying transactional scope) is released when the
    context manager exits.

    Args:
        registry: The engine registry built by ``build_registry()``.
        catalog: The ``Global_Catalog`` engine used to look up the tenant row.
        ctx: A ``TenantContext`` already validated by ``get_tenant_context``.

    Yields:
        An :class:`~sqlalchemy.ext.asyncio.AsyncConnection` scoped to the
        tenant's schema (``STARTUP_POOL``) or silo database (``ENTERPRISE_SILO``).

    Raises:
        TenantResolutionError: If ``ctx.tenant_id`` has no catalog row
            (Requirement 8.4). No connection is yielded.
        SiloRoutingError: If an ``ENTERPRISE_SILO`` tenant has a null/empty
            ``db_connection_string`` (Requirements 7.3, 8.2). No connection is
            yielded and there is no pool fallback.
    """
    target = await _resolve_target(registry, catalog, ctx)

    async with target.engine.connect() as connection:
        if target.schema_name is not None:
            # Scope unqualified (schema=None) template names to this tenant's
            # schema only; SQLAlchemy quotes the identifier safely. On the async
            # connection ``execution_options`` is a coroutine and must be awaited
            # — it returns the schema-scoped connection to yield.
            connection = await connection.execution_options(
                schema_translate_map={None: target.schema_name}
            )
        yield connection
