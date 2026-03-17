from abc import ABC, abstractmethod
from uuid import UUID
from domain.shared.base_event import DomainEvent

class EventStorePort(ABC):
    @abstractmethod
    async def append(self, events: list[DomainEvent], actor_metadata: dict) -> None: ...

    @abstractmethod
    async def load(self, aggregate_id: UUID, aggregate_type: str) -> list[DomainEvent]: ...

    @abstractmethod
    async def load_all_since(self, since_version: int, aggregate_type: str) -> list[DomainEvent]: ...

    @abstractmethod
    async def get_audit_log(self, filters: dict) -> list[dict]: ...

    @abstractmethod
    async def list_events(self, event_type: str | None = None) -> list[DomainEvent]: ...
