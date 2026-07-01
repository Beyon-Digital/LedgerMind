"""Connection configuration and the async engine registry.

This module is the **sole place** database engines are constructed for the
``apps/api`` persistence layer. It reads every connection parameter from the
environment (never from a hardcoded literal), validates presence fail-fast, and
exposes the two long-lived base engines — one for the ``Global_Catalog`` and one
for the ``Tenant_Storage_Pool`` — plus a bounded, per-DSN cache of dedicated
``ENTERPRISE_SILO`` engines.

Design references:

* :class:`DbSettings` — an immutable bundle of one target's connection
  parameters, with :meth:`DbSettings.async_url` rendering the
  ``postgresql+asyncpg://`` URL consumed by ``create_async_engine``
  (Requirements 1.2, 1.3).
* :func:`load_settings` — reads ``{prefix}_HOST|PORT|DB|USER|PASSWORD`` for a
  ``prefix`` in ``{"GLOBAL_CATALOG", "TENANT_POOL"}`` and raises
  :class:`~finops_api.db.errors.PersistenceConfigError` naming the *first*
  missing/empty variable before any engine is built (Requirement 1.4).
* :class:`EngineRegistry` — holds the two distinct base engines and the silo
  cache; :meth:`EngineRegistry.silo_engine` lazily builds and reuses one engine
  per DSN; :meth:`EngineRegistry.dispose_all` releases every pool
  (Requirements 1.1, 1.5).
* :func:`build_registry` — constructs the two base engines fail-fast, validating
  *both* targets' configuration before opening either (Requirements 1.1, 1.4).
"""

from __future__ import annotations

import os
from dataclasses import dataclass, field

from sqlalchemy.engine import URL
from sqlalchemy.ext.asyncio import AsyncEngine, create_async_engine

from finops_api.db.errors import PersistenceConfigError

__all__ = [
    "DbSettings",
    "load_settings",
    "EngineRegistry",
    "build_registry",
]

#: The SQLAlchemy dialect+driver pair selecting the asyncpg async driver
#: (Requirement 1.3). Every URL this module emits carries this scheme.
ASYNC_DRIVER = "postgresql+asyncpg"

#: Accepted configuration prefixes, each mapping to one isolated PostgreSQL
#: logical environment (PRD §1.2).
GLOBAL_CATALOG_PREFIX = "GLOBAL_CATALOG"
TENANT_POOL_PREFIX = "TENANT_POOL"

#: The per-target environment variable suffixes, in the order they are checked.
#: ``load_settings`` reports the *first* of these that is missing/empty, so the
#: order here is the order of precedence in error messages (Requirement 1.4).
_HOST_SUFFIX = "HOST"
_PORT_SUFFIX = "PORT"
_DB_SUFFIX = "DB"
_USER_SUFFIX = "USER"
_PASSWORD_SUFFIX = "PASSWORD"


def _require_env(prefix: str, suffix: str) -> str:
    """Return a required environment variable's value or raise fail-fast.

    Reads ``f"{prefix}_{suffix}"`` from the process environment and treats both
    an absent variable and a present-but-empty/whitespace-only value as a
    configuration failure.

    Args:
        prefix: The target prefix, e.g. ``"GLOBAL_CATALOG"``.
        suffix: The parameter suffix, e.g. ``"HOST"``.

    Returns:
        The variable's value with surrounding whitespace stripped.

    Raises:
        PersistenceConfigError: If the variable is absent or empty, naming the
            exact variable.
    """
    variable_name = f"{prefix}_{suffix}"
    raw = os.environ.get(variable_name)
    if raw is None or raw.strip() == "":
        raise PersistenceConfigError(variable_name)
    return raw.strip()


@dataclass(frozen=True)
class DbSettings:
    """Immutable connection parameters for a single PostgreSQL target.

    All fields are sourced from the environment by :func:`load_settings`; the
    ``password`` is never logged and never appears as a source literal. The
    dataclass is frozen so a loaded configuration cannot be mutated after
    validation.

    Attributes:
        host: The PostgreSQL server hostname.
        port: The PostgreSQL server TCP port.
        database: The target database name.
        user: The connecting role name.
        password: The connecting role's secret (sourced from env / Key Vault).
    """

    host: str
    port: int
    database: str
    user: str
    password: str = field(repr=False)

    def url(self) -> URL:
        """Return the SQLAlchemy :class:`~sqlalchemy.engine.URL` for this target.

        Building the URL through :meth:`URL.create` guarantees correct escaping
        of any special characters in the user or password, so credentials drawn
        from a secret store round-trip safely into the connection string.

        Returns:
            A :class:`~sqlalchemy.engine.URL` using the ``postgresql+asyncpg``
            driver.
        """
        return URL.create(
            ASYNC_DRIVER,
            username=self.user,
            password=self.password,
            host=self.host,
            port=self.port,
            database=self.database,
        )

    def async_url(self) -> str:
        """Return the ``postgresql+asyncpg://`` URL string for this target.

        Returns:
            The fully rendered async URL, with the password included (this value
            is intended for ``create_async_engine`` and must never be logged).
        """
        return self.url().render_as_string(hide_password=False)


def load_settings(prefix: str) -> DbSettings:
    """Load one target's connection settings from the environment, fail-fast.

    Reads ``{prefix}_HOST``, ``{prefix}_PORT``, ``{prefix}_DB``,
    ``{prefix}_USER``, and ``{prefix}_PASSWORD``. Variables are checked in that
    order; the first absent/empty one raises a
    :class:`~finops_api.db.errors.PersistenceConfigError` naming it, before any
    engine is constructed (Requirement 1.4). No connection literal appears in
    source — every value comes from the environment (Requirement 1.2).

    Args:
        prefix: The target prefix, one of ``"GLOBAL_CATALOG"`` or
            ``"TENANT_POOL"``.

    Returns:
        A frozen :class:`DbSettings` for the requested target.

    Raises:
        PersistenceConfigError: If any required variable is missing/empty, or if
            ``{prefix}_PORT`` is not a valid integer.
    """
    host = _require_env(prefix, _HOST_SUFFIX)
    port_raw = _require_env(prefix, _PORT_SUFFIX)
    database = _require_env(prefix, _DB_SUFFIX)
    user = _require_env(prefix, _USER_SUFFIX)
    password = _require_env(prefix, _PASSWORD_SUFFIX)

    try:
        port = int(port_raw)
    except ValueError as exc:
        # A non-integer port is as much a configuration error as a missing one;
        # surface it against the same named variable and never build an engine.
        raise PersistenceConfigError(f"{prefix}_{_PORT_SUFFIX}") from exc

    return DbSettings(
        host=host,
        port=port,
        database=database,
        user=user,
        password=password,
    )


def _create_engine(settings: DbSettings) -> AsyncEngine:
    """Construct a single async engine for ``settings``.

    Centralizes engine construction so every handle is created with identical,
    auditable options: SQL echo disabled (never leak credentials/queries into
    logs) and connection pre-ping enabled for resilience against stale pooled
    connections.

    Args:
        settings: The validated connection parameters.

    Returns:
        A new :class:`~sqlalchemy.ext.asyncio.AsyncEngine`.
    """
    return create_async_engine(settings.url(), echo=False, pool_pre_ping=True)


class EngineRegistry:
    """Holds the two base async engines plus a per-DSN silo engine cache.

    The ``global_catalog_engine`` and ``tenant_pool_engine`` are **distinct**
    handles: a statement issued on one executes against its own configured
    target and never the other (Requirement 1.5). Dedicated
    ``ENTERPRISE_SILO`` engines are built lazily and memoized by their
    connection string, so repeated routing to the same silo reuses one pool
    (Requirement 1.3).

    Attributes:
        global_catalog_engine: The engine bound to the ``Global_Catalog``.
        tenant_pool_engine: The engine bound to the ``Tenant_Storage_Pool``.
    """

    def __init__(
        self,
        global_catalog_engine: AsyncEngine,
        tenant_pool_engine: AsyncEngine,
    ) -> None:
        self.global_catalog_engine = global_catalog_engine
        self.tenant_pool_engine = tenant_pool_engine
        self._silo_engines: dict[str, AsyncEngine] = {}

    def silo_engine(self, db_connection_string: str) -> AsyncEngine:
        """Return the cached async engine for an ``ENTERPRISE_SILO`` DSN.

        The first request for a given DSN builds and caches an engine; later
        requests for the same DSN return the identical instance, so each silo
        database is reached through exactly one pool.

        Args:
            db_connection_string: The silo database's async DSN
                (``postgresql+asyncpg://...``).

        Returns:
            The :class:`~sqlalchemy.ext.asyncio.AsyncEngine` for that DSN.

        Raises:
            ValueError: If ``db_connection_string`` is empty.
        """
        if not db_connection_string:
            raise ValueError("db_connection_string must be a non-empty DSN")
        engine = self._silo_engines.get(db_connection_string)
        if engine is None:
            engine = create_async_engine(
                db_connection_string, echo=False, pool_pre_ping=True
            )
            self._silo_engines[db_connection_string] = engine
        return engine

    async def dispose_all(self) -> None:
        """Dispose every engine's connection pool — the two bases and all silos.

        Safe to call during application shutdown; after disposal the registry's
        silo cache is cleared so a subsequent :meth:`silo_engine` rebuilds.
        """
        await self.global_catalog_engine.dispose()
        await self.tenant_pool_engine.dispose()
        for engine in self._silo_engines.values():
            await engine.dispose()
        self._silo_engines.clear()


def build_registry() -> EngineRegistry:
    """Build the engine registry fail-fast from the environment.

    Loads *both* the ``GLOBAL_CATALOG`` and ``TENANT_POOL`` settings before
    constructing any engine, so a missing/empty variable for either target
    raises a :class:`~finops_api.db.errors.PersistenceConfigError` naming the
    variable and **no** engine is opened (Requirements 1.1, 1.4). The two
    resulting engines are distinct handles (Requirement 1.5).

    Returns:
        A ready :class:`EngineRegistry` with both base engines constructed.

    Raises:
        PersistenceConfigError: If any required connection variable is missing
            or empty.
    """
    # Validate both configurations first; if either is incomplete this raises
    # before a single engine (and its connection pool) is constructed.
    global_catalog_settings = load_settings(GLOBAL_CATALOG_PREFIX)
    tenant_pool_settings = load_settings(TENANT_POOL_PREFIX)

    global_catalog_engine = _create_engine(global_catalog_settings)
    tenant_pool_engine = _create_engine(tenant_pool_settings)

    return EngineRegistry(
        global_catalog_engine=global_catalog_engine,
        tenant_pool_engine=tenant_pool_engine,
    )
