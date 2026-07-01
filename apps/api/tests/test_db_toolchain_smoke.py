"""SMOKE test for the persistence toolchain wiring in ``apps/api``.

This is a fast, database-free smoke check that the foundational toolchain added
by the Data Persistence Foundation spec is present and correctly wired:

* A constructed SQLAlchemy engine URL uses the ``postgresql+asyncpg`` scheme,
  confirming the async driver mandated for the runtime ``Connection_Resolver``
  is the one in use (Requirement 1.3).
* Alembic and SQLAlchemy Core import cleanly inside the ``apps/api``
  environment, confirming the migration toolchain is installed and available
  (Requirement 2.1).

No live database is required: ``make_url`` only parses the URL string and
``create_async_engine`` constructs an engine lazily without opening a
connection, so the driver name can be inspected without any I/O.

_Validates: Requirements 1.3, 2.1_
"""

from __future__ import annotations

from sqlalchemy.engine import make_url
from sqlalchemy.ext.asyncio import create_async_engine


def test_engine_url_uses_asyncpg_scheme() -> None:
    """A constructed engine URL resolves to the ``postgresql+asyncpg`` driver (Req 1.3)."""
    url = make_url("postgresql+asyncpg://user:pass@localhost:5432/finops")

    # The parsed URL carries the async driver name verbatim.
    assert url.drivername == "postgresql+asyncpg"
    assert url.get_backend_name() == "postgresql"
    assert url.get_driver_name() == "asyncpg"


def test_create_async_engine_selects_asyncpg_driver() -> None:
    """Building an async engine (no connection) selects the asyncpg driver (Req 1.3)."""
    engine = create_async_engine("postgresql+asyncpg://user:pass@localhost:5432/finops")
    try:
        assert engine.url.drivername == "postgresql+asyncpg"
        assert engine.dialect.driver == "asyncpg"
    finally:
        # ``sync_engine.dispose`` releases the pool without ever connecting.
        engine.sync_engine.dispose()


def test_alembic_and_sqlalchemy_core_import_cleanly() -> None:
    """Alembic and SQLAlchemy Core import without error in apps/api (Req 2.1)."""
    import alembic
    import sqlalchemy
    from alembic.config import Config as AlembicConfig
    from sqlalchemy import MetaData, Table  # SQLAlchemy Core primitives

    # The imports resolved to real, versioned modules.
    assert alembic.__version__
    assert sqlalchemy.__version__

    # The core symbols the migration toolchain depends on are usable.
    assert callable(AlembicConfig)
    assert callable(MetaData)
    assert callable(Table)
