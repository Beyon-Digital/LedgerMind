"""Persistence-layer exceptions for the Data Persistence Foundation.

This module defines the small, explicit exception hierarchy raised by the
``apps/api`` persistence layer (the engine registry, the ``Schema_Provisioner``,
and the ``Connection_Resolver``). Each exception carries the offending
identifier — the missing environment variable, the unresolvable tenant, or the
misconfigured silo tenant — both as a structured attribute and inside its
human-readable message, so failures are self-describing in logs and tests.

The exceptions are deliberately distinct types so callers and property tests can
assert on the precise failure mode:

* :class:`PersistenceConfigError` — a required connection environment variable
  is absent or empty at startup; fail fast before any engine is opened
  (Requirement 1.4).
* :class:`TenantResolutionError` — a ``TenantContext`` references a ``tenant_id``
  with no corresponding row in the ``Global_Catalog`` ``tenants`` table; no
  connection is returned (Requirement 8.4).
* :class:`SiloRoutingError` — an ``ENTERPRISE_SILO`` tenant has a null/empty
  ``db_connection_string`` when a connection is requested; the resolver refuses
  to fall back to the shared pool (Requirements 7.3, 8.2).
"""

from __future__ import annotations

__all__ = [
    "PersistenceError",
    "PersistenceConfigError",
    "TenantResolutionError",
    "SiloRoutingError",
]


class PersistenceError(Exception):
    """Base class for all persistence-layer failures.

    Catching this type captures every configuration, resolution, and routing
    failure raised by the persistence layer without catching unrelated
    exceptions.
    """


class PersistenceConfigError(PersistenceError):
    """A required connection environment variable is missing or empty.

    Raised at startup by the engine-registry configuration loader when a
    required connection parameter (host, port, database, user, or password) for
    the ``Global_Catalog`` or ``Tenant_Storage_Pool`` is absent or empty. The
    persistence layer fails fast and never opens a partially configured
    connection (Requirement 1.4).

    Attributes:
        variable_name: The name of the offending environment variable.
    """

    def __init__(self, variable_name: str) -> None:
        self.variable_name = variable_name
        super().__init__(f"{variable_name} is missing or empty")


class TenantResolutionError(PersistenceError):
    """A ``TenantContext`` references a tenant absent from the catalog.

    Raised by the ``Connection_Resolver`` when a ``tenant_id`` has no
    corresponding row in the ``Global_Catalog`` ``tenants`` table. No connection
    is returned (Requirement 8.4).

    Attributes:
        tenant_id: The unresolvable tenant identifier.
    """

    def __init__(self, tenant_id: object) -> None:
        self.tenant_id = tenant_id
        super().__init__(f"No tenant found in Global_Catalog for tenant_id={tenant_id!r}")


class SiloRoutingError(PersistenceError):
    """An ``ENTERPRISE_SILO`` tenant is missing its connection string.

    Raised by the ``Connection_Resolver`` when an ``ENTERPRISE_SILO`` tenant has
    a null or empty ``db_connection_string`` at the time a connection is
    requested. The resolver never falls back to the ``Tenant_Storage_Pool``
    (Requirements 7.3, 8.2).

    Attributes:
        tenant_id: The misconfigured silo tenant's identifier.
    """

    def __init__(self, tenant_id: object) -> None:
        self.tenant_id = tenant_id
        super().__init__(
            "ENTERPRISE_SILO tenant is misconfigured: missing db_connection_string "
            f"for tenant_id={tenant_id!r}"
        )
