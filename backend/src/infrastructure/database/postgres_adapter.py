from __future__ import annotations

import asyncio
from pathlib import Path

from alembic import command
from alembic.config import Config
from psycopg import OperationalError, connect, sql
from sqlalchemy.engine import URL, make_url

from config.settings import Settings
from infrastructure.database.sqlite_adapter import SQLiteAdapter


class PostgresAdapter(SQLiteAdapter):
    def __init__(self, app_settings: Settings):
        super().__init__(app_settings)
        self._settings = app_settings
        self._app_url = make_url(app_settings.database_url)

    async def initialise(self) -> None:
        await asyncio.to_thread(self._ensure_role_and_database)
        await self.run_migrations()

    async def run_migrations(self) -> None:
        await asyncio.to_thread(self._run_alembic_upgrade)

    def _run_alembic_upgrade(self) -> None:
        config = Config()
        backend_dir = Path(__file__).resolve().parents[3]
        config.set_main_option("script_location", str(backend_dir / "alembic"))
        config.set_main_option(
            "sqlalchemy.url", self._sqlalchemy_sync_url(self._app_url)
        )
        command.upgrade(config, "head")

    def _ensure_role_and_database(self) -> None:
        username = self._app_url.username
        database = self._app_url.database
        if not username or not database:
            raise RuntimeError(
                "DATABASE_URL must include username and database name for Postgres bootstrap."
            )

        admin_url = self._resolve_admin_url()
        admin_dsn = self._psycopg_dsn(admin_url)
        role_password = self._app_url.password

        try:
            with connect(admin_dsn, autocommit=True) as conn:
                with conn.cursor() as cur:
                    cur.execute(
                        "SELECT 1 FROM pg_roles WHERE rolname = %s", (username,)
                    )
                    role_exists = cur.fetchone() is not None
                    if not role_exists:
                        if role_password:
                            cur.execute(
                                sql.SQL("CREATE ROLE {} LOGIN PASSWORD {}").format(
                                    sql.Identifier(username),
                                    sql.Literal(role_password),
                                ),
                            )
                        else:
                            cur.execute(
                                sql.SQL("CREATE ROLE {} LOGIN").format(
                                    sql.Identifier(username)
                                ),
                            )

                    cur.execute(
                        "SELECT 1 FROM pg_database WHERE datname = %s", (database,)
                    )
                    db_exists = cur.fetchone() is not None
                    if not db_exists:
                        cur.execute(
                            sql.SQL("CREATE DATABASE {} OWNER {}").format(
                                sql.Identifier(database),
                                sql.Identifier(username),
                            )
                        )
        except OperationalError as exc:
            raise RuntimeError(
                "Failed to bootstrap Postgres. Set DATABASE_ADMIN_URL (or POSTGRES_SUPERUSER and "
                "POSTGRES_SUPERUSER_PASSWORD) with a user that can CREATE ROLE and CREATE DATABASE."
            ) from exc

    def _resolve_admin_url(self) -> URL:
        if self._settings.database_admin_url:
            return make_url(self._settings.database_admin_url)

        if self._settings.postgres_superuser:
            return self._app_url.set(
                drivername="postgresql+psycopg",
                username=self._settings.postgres_superuser,
                password=self._settings.postgres_superuser_password or None,
                database="postgres",
            )

        return self._app_url.set(drivername="postgresql+psycopg", database="postgres")

    @staticmethod
    def _sqlalchemy_sync_url(url: URL) -> str:
        sync_url = url
        if url.drivername.startswith("postgresql+"):
            sync_url = url.set(drivername="postgresql+psycopg")
        return sync_url.render_as_string(hide_password=False)

    @staticmethod
    def _psycopg_dsn(url: URL) -> str:
        dsn_url = url
        if url.drivername.startswith("postgresql+"):
            dsn_url = url.set(drivername="postgresql")
        return dsn_url.render_as_string(hide_password=False)
