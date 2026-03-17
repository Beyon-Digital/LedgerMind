from abc import ABC, abstractmethod

class StoragePort(ABC):
    @abstractmethod
    async def put(self, key: str, content: bytes) -> str: ...
    @abstractmethod
    async def get(self, key: str) -> bytes: ...
