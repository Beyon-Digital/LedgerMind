from __future__ import annotations

from contextlib import asynccontextmanager
from typing import AsyncIterator

from sqlalchemy.ext.asyncio import AsyncSession, async_sessionmaker, create_async_engine

from application.ports.database_port import DatabasePort
from config.settings import Settings
from infrastructure.database.base import Base


class SQLiteAdapter(DatabasePort):
    def __init__(self, app_settings: Settings):
        self._engine = create_async_engine(app_settings.database_url, future=True)
        self._session_factory = async_sessionmaker(self._engine, expire_on_commit=False, class_=AsyncSession)

    async def initialise(self) -> None:
        async with self._engine.begin() as conn:
            await conn.run_sync(Base.metadata.create_all)

    @asynccontextmanager
    async def session(self) -> AsyncIterator[AsyncSession]:
        async with self._session_factory() as session:
            yield session

    async def run_migrations(self) -> None:
        await self.initialise()

    async def health_check(self) -> bool:
        try:
            async with self._engine.begin():
                return True
        except Exception:
            return False
