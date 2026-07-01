"""Alembic environment for the ``global_catalog`` migration set.

This set targets the Global Catalog database and is permanently bound to the
fixed ``global_catalog`` schema (PRD §2.1). Its Alembic version table lives at
``global_catalog.alembic_version`` so the catalog's migration history is tracked
inside its own schema, separate from any tenant template history
(Req 2.1, 2.6, 3.1).

Migrations run **synchronously** even though the runtime Connection_Resolver is
async (per the requirements, migrations may execute synchronously). The engine
is normally supplied programmatically by the Migration_Runner via
``config.attributes["connection"]``; when run from the CLI
(``uv run alembic -n global_catalog ...``) it falls back to building a sync
engine from the ini configuration.
"""

from logging.config import fileConfig

from sqlalchemy import engine_from_config, pool, text

from alembic import context

from finops_api.db.tables import global_metadata

# The fixed schema this migration set is bound to (PRD §2.1).
GLOBAL_CATALOG_SCHEMA = "global_catalog"

# this is the Alembic Config object, which provides
# access to the values within the .ini file in use.
config = context.config

# Interpret the config file for Python logging.
if config.config_file_name is not None:
    fileConfig(config.config_file_name)

# Autogenerate targets the catalog MetaData (bound to the global_catalog schema).
target_metadata = global_metadata


def _configure_context(**kwargs) -> None:
    """Apply the catalog-specific context configuration shared by all modes."""
    context.configure(
        target_metadata=target_metadata,
        # Pin the Alembic version table inside the global_catalog schema so the
        # catalog tracks its own history at global_catalog.alembic_version.
        version_table_schema=GLOBAL_CATALOG_SCHEMA,
        # Emit/inspect schema-qualified objects so the fixed global_catalog
        # schema is handled during autogenerate and comparison.
        include_schemas=True,
        compare_type=True,
        compare_server_default=True,
        **kwargs,
    )


def _ensure_catalog_schema(connection) -> None:
    """Create the ``global_catalog`` schema if it does not yet exist.

    The Alembic version table is bound to ``global_catalog.alembic_version``
    (``version_table_schema``), and Alembic creates that version table *before*
    running any revision. On a fresh database the ``global_catalog`` schema does
    not exist yet, so this idempotent ``CREATE SCHEMA IF NOT EXISTS`` must run
    first or the version-table bootstrap fails. The base revision also issues the
    same statement so the migration remains self-contained for offline SQL.
    """
    connection.execute(text(f"CREATE SCHEMA IF NOT EXISTS {GLOBAL_CATALOG_SCHEMA}"))


def run_migrations_offline() -> None:
    """Run migrations in 'offline' mode (emit SQL without a live DBAPI)."""
    url = config.get_main_option("sqlalchemy.url")
    _configure_context(
        url=url,
        literal_binds=True,
        dialect_opts={"paramstyle": "named"},
    )

    with context.begin_transaction():
        context.run_migrations()


def run_migrations_online() -> None:
    """Run migrations in 'online' mode against a live (synchronous) connection.

    The Migration_Runner supplies an already-open connection through
    ``config.attributes["connection"]``. When absent (CLI usage), a synchronous
    engine is constructed from the ini section instead.
    """
    connection = config.attributes.get("connection", None)

    if connection is not None:
        _ensure_catalog_schema(connection)
        _configure_context(connection=connection)
        with context.begin_transaction():
            context.run_migrations()
        return

    connectable = engine_from_config(
        config.get_section(config.config_ini_section, {}),
        prefix="sqlalchemy.",
        poolclass=pool.NullPool,
    )

    with connectable.connect() as connection:
        _ensure_catalog_schema(connection)
        _configure_context(connection=connection)
        with context.begin_transaction():
            context.run_migrations()


if context.is_offline_mode():
    run_migrations_offline()
else:
    run_migrations_online()
