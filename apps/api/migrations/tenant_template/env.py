"""Alembic environment for the ``tenant_template`` migration set.

This set is **parameterized by target schema**: the same versioned migrations
apply into any pool schema (``tenant_<uuid>``) or a silo database's ``public``
schema. Each target carries its **own** ``alembic_version`` row inside its own
schema, so version tracking is per-tenant and idempotency is per-target
(Req 2.6, 9.4).

Schema resolution (in priority order):

1. A programmatic ``target_schema`` placed on ``config.attributes`` by the
   ``Migration_Runner`` (task 6.7).
2. The ``-x schema=<name>`` CLI argument, e.g.::

       uv run alembic -n tenant_template -x schema=tenant_<uuid> upgrade head

The resolved name is validated through
:func:`finops_api.db.identifiers.assert_safe_schema_name` — the single SQL-safe
gate — before it reaches any ``schema_translate_map`` or version-table site. No
implicit default is applied: a silo invocation must pass ``schema=public``
explicitly, so an unparameterized invocation fails loudly rather than writing
into the wrong schema.

Once resolved, the migration context is configured with:

* ``version_table_schema=<name>`` — each target keeps its own ``alembic_version``.
* ``schema_translate_map={None: <name>}`` — unqualified template tables (the
  ``tenant_metadata`` tables have no bound schema) resolve into ``<name>``.

Migrations run **synchronously**. Online runs accept a programmatic (sync)
connection via ``config.attributes["connection"]`` when present (the
``Migration_Runner`` path), otherwise an engine is built from the ini section
for the CLI path.
"""

from __future__ import annotations

from logging.config import fileConfig

from sqlalchemy import engine_from_config, pool

from alembic import context
from finops_api.db.identifiers import assert_safe_schema_name
from finops_api.db.tables import tenant_metadata

# The Alembic Config object provides access to values in the .ini file in use.
config = context.config

# Interpret the config file for Python logging.
if config.config_file_name is not None:
    fileConfig(config.config_file_name)

# Autogenerate targets the per-tenant template tables. Their schema is bound at
# apply time via schema_translate_map rather than on the MetaData itself.
target_metadata = tenant_metadata


def _resolve_target_schema() -> str:
    """Resolve and validate the target schema for this invocation.

    Resolution order: a programmatic ``target_schema`` on ``config.attributes``
    (the ``Migration_Runner`` path), then the ``-x schema=<name>`` CLI argument.
    The chosen name is validated as SQL-safe before use.

    Returns:
        The validated, SQL-safe target schema name.

    Raises:
        ValueError: If no schema was supplied, or the supplied name is not a
            SQL-safe PostgreSQL schema identifier.
    """
    schema = config.attributes.get("target_schema")
    if not schema:
        schema = context.get_x_argument(as_dictionary=True).get("schema")
    if not schema:
        raise ValueError(
            "tenant_template requires a target schema; supply it via "
            "'-x schema=<name>' on the CLI (use 'schema=public' for a silo) or "
            "config.attributes['target_schema'] programmatically."
        )
    return assert_safe_schema_name(schema)


def run_migrations_offline() -> None:
    """Run migrations in 'offline' mode (emit SQL without a DBAPI connection).

    The target schema still scopes both the emitted DDL (via
    ``schema_translate_map``) and the ``alembic_version`` table (via
    ``version_table_schema``).
    """
    target_schema = _resolve_target_schema()
    url = config.get_main_option("sqlalchemy.url")
    context.configure(
        url=url,
        target_metadata=target_metadata,
        literal_binds=True,
        dialect_opts={"paramstyle": "named"},
        version_table_schema=target_schema,
        include_schemas=True,
    )
    with context.begin_transaction():
        context.run_migrations()


def _configure_and_run(connection) -> None:
    """Configure the migration context against ``connection`` and run it.

    The connection is scoped so that unqualified template tables resolve into
    the target schema, and the ``alembic_version`` table lives in that same
    schema.

    Args:
        connection: A synchronous SQLAlchemy connection bound to the target
            database (pool engine or silo engine).
    """
    target_schema = _resolve_target_schema()
    # Scope unqualified names (the template tables carry no schema) into the
    # target schema. This quotes the identifier rather than building raw SQL.
    connection = connection.execution_options(
        schema_translate_map={None: target_schema}
    )
    context.configure(
        connection=connection,
        target_metadata=target_metadata,
        version_table_schema=target_schema,
        include_schemas=True,
    )
    with context.begin_transaction():
        context.run_migrations()


def run_migrations_online() -> None:
    """Run migrations in 'online' mode against a real connection.

    Uses a programmatic connection from ``config.attributes['connection']`` when
    present (the ``Migration_Runner`` path), otherwise builds a synchronous
    engine from the ini section for the CLI path.
    """
    connectable = config.attributes.get("connection")
    if connectable is not None:
        _configure_and_run(connectable)
        return

    engine = engine_from_config(
        config.get_section(config.config_ini_section, {}),
        prefix="sqlalchemy.",
        poolclass=pool.NullPool,
    )
    with engine.connect() as connection:
        _configure_and_run(connection)


if context.is_offline_mode():
    run_migrations_offline()
else:
    run_migrations_online()
