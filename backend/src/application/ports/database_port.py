from abc import ABC, abstractmethod
from contextlib import asynccontextmanager
from typing import AsyncIterator

class DatabasePort(ABC):
    @abstractmethod
    @asynccontextmanager
    async def session(self) -> AsyncIterator[object]:
        yield None

    @abstractmethod
    async def run_migrations(self) -> None: ...

    @abstractmethod
    async def health_check(self) -> bool: ...
