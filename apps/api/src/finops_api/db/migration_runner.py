"""Programmatic Migration_Runner for the two Alembic migration sets.

This module is the importable, async-friendly entry point that applies the two
independently invocable Alembic migration sets defined under ``apps/api/migrations``
(Req 2.1, 2.2, 2.6):

* :func:`upgrade_global_catalog` — applies the ``global_catalog`` set into the
  fixed ``global_catalog`` schema of the catalog database.
* :func:`upgrade_tenant_template` — applies the ``tenant_template`` set into an
  arbitrary, SQL-safe target schema (a pool schema such as ``tenant_<uuid>`` or a
  silo database's ``public`` schema), each target carrying its own
  ``alembic_version`` row.

Both functions accept an :class:`~sqlalchemy.ext.asyncio.AsyncEngine` (the runtime
uses the ``asyncpg`` async driver), while Alembic itself runs **synchronously**.
The bridge is SQLAlchemy's :meth:`AsyncConnection.run_sync`: we open an async
connection, hand the underlying synchronous connection to Alembic through
``config.attributes["connection"]`` (the contract each set's ``env.py`` already
implements), and invoke :func:`alembic.command.upgrade` with target ``"head"``.

``upgrade head`` applies only the not-yet-applied revisions in predecessor order
and is a success no-op when the target is already at head (Req 2.3, 2.4, 9.1,
9.2). When a target's schema has drifted, re-running brings it back to the
expected definitions via the ordered revisions (Req 2.5).

The target schema for :func:`upgrade_tenant_template` is validated through
:func:`finops_api.db.identifiers.assert_safe_schema_name` — the single SQL-safe
gate — before it reaches the ``schema_translate_map``/``version_table_schema``
sites configured by ``env.py``, and before it is interpolated into the idempotent
``CREATE SCHEMA IF NOT EXISTS`` that guarantees the ``alembic_version`` table has
a schema to live in.
"""

from __future__ import annotations

from pathlib import Path

from sqlalchemy import Connection, text
from sqlalchemy.ext.asyncio import AsyncEngine

from alembic import command
from alembic.config import Config

from finops_api.db.identifiers import assert_safe_schema_name

__all__ = [
    "upgrade_global_catalog",
    "upgrade_tenant_template",
]

#: The named ``[global_catalog]`` section of ``alembic.ini`` (its own
#: ``script_location`` and version history).
_GLOBAL_CATALOG_SECTION = "global_catalog"
#: The named ``[tenant_template]`` section of ``alembic.ini``.
_TENANT_TEMPLATE_SECTION = "tenant_template"

#: The Alembic revision target meaning "every not-yet-applied revision, in
#: predecessor order" (a no-op when already at the latest revision).
_HEAD = "head"


def _alembic_ini_path() -> Path:
    """Return the absolute path to ``apps/api/alembic.ini``.

    This module lives at ``apps/api/src/finops_api/db/migration_runner.py``; the
    ini file sits at the ``apps/api`` project root, four parents up. Resolving it
    relative to ``__file__`` keeps the runner independent of the process's
    current working directory.

    Returns:
        The absolute path to the project's ``alembic.ini``.

    Raises:
        FileNotFoundError: If ``alembic.ini`` is not found at the expected
            location.
    """
    ini_path = Path(__file__).resolve().parents[3] / "alembic.ini"
    if not ini_path.is_file():
        raise FileNotFoundError(f"alembic.ini not found at {ini_path}")
    return ini_path


def _build_config(section_name: str) -> Config:
    """Build an Alembic :class:`Config` bound to one named ini section.

    Selecting the section via ``ini_section`` makes Alembic read that section's
    ``script_location`` (and other options), so the same ``alembic.ini`` drives
    two independent migration sets with separate version histories.

    Args:
        section_name: The ini section to select — ``"global_catalog"`` or
            ``"tenant_template"``.

    Returns:
        A configured :class:`alembic.config.Config` for that migration set.
    """
    return Config(str(_alembic_ini_path()), ini_section=section_name)


async def upgrade_global_catalog(engine: AsyncEngine) -> None:
    """Apply the ``global_catalog`` migration set to head over ``engine``.

    Opens an async connection on the catalog ``engine`` and runs Alembic
    synchronously against the underlying sync connection (supplied to ``env.py``
    via ``config.attributes["connection"]``). The set's ``env.py`` ensures the
    ``global_catalog`` schema exists and binds ``alembic_version`` inside it, then
    applies every not-yet-applied revision in predecessor order. When the catalog
    is already at head this is a success no-op (Req 2.3, 2.4, 9.1); when the
    schema has drifted the ordered revisions restore the expected definitions
    (Req 2.5).

    Args:
        engine: The async engine bound to the ``Global_Catalog`` database.
    """
    config = _build_config(_GLOBAL_CATALOG_SECTION)

    def _run(sync_connection: Connection) -> None:
        config.attributes["connection"] = sync_connection
        command.upgrade(config, _HEAD)

    # ``engine.begin()`` owns the transaction and commits it when the block
    # exits. Alembic, handed a connection that is already in a transaction, does
    # not itself commit (it defers to the supplying caller), so the surrounding
    # ``begin()`` is what persists the applied revisions.
    async with engine.begin() as connection:
        await connection.run_sync(_run)


async def upgrade_tenant_template(engine: AsyncEngine, target_schema: str) -> None:
    """Apply the ``tenant_template`` migration set into ``target_schema``.

    The same versioned template migrations apply into any SQL-safe target schema
    — a pool schema (``tenant_<uuid>``) or a silo database's ``public`` schema —
    each target carrying its own ``alembic_version`` row (Req 2.6, 9.4).

    ``target_schema`` is validated through :func:`assert_safe_schema_name` before
    use. The validated name is then:

    1. interpolated into an idempotent ``CREATE SCHEMA IF NOT EXISTS`` so the
       schema exists for the ``alembic_version`` table Alembic bootstraps (the
       validation guarantees this interpolation carries no injection vector); and
    2. placed on ``config.attributes["target_schema"]`` so the set's ``env.py``
       binds ``version_table_schema=<name>`` and
       ``schema_translate_map={None: <name>}`` — resolving unqualified template
       tables into the target and no other (Req 2.6).

    ``upgrade head`` applies only the pending revisions in predecessor order and
    is a success no-op when the target is already at head (Req 2.3, 2.4, 9.2).

    Args:
        engine: The async engine bound to the target database — the
            ``tenant_pool_engine`` for a pool schema or a silo engine for a
            dedicated database (where ``target_schema`` is ``"public"``).
        target_schema: The destination schema name; validated SQL-safe.

    Raises:
        ValueError: If ``target_schema`` is not a SQL-safe schema identifier.
    """
    safe_schema = assert_safe_schema_name(target_schema)

    config = _build_config(_TENANT_TEMPLATE_SECTION)
    # env.py reads this to bind version_table_schema + schema_translate_map.
    config.attributes["target_schema"] = safe_schema

    def _run(sync_connection: Connection) -> None:
        # The schema must exist before Alembic creates alembic_version inside it.
        # safe_schema passed assert_safe_schema_name, so this interpolation is
        # injection-proof; IF NOT EXISTS keeps it idempotent (Req 9.4).
        sync_connection.execute(
            text(f"CREATE SCHEMA IF NOT EXISTS {safe_schema}")
        )
        config.attributes["connection"] = sync_connection
        command.upgrade(config, _HEAD)

    # ``engine.begin()`` owns and commits the transaction on exit (see
    # ``upgrade_global_catalog``): the schema creation and the applied template
    # revisions persist together.
    async with engine.begin() as connection:
        await connection.run_sync(_run)
