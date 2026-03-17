from uuid import UUID
from domain.shared.base_event import DomainEvent
from application.ports.event_store_port import EventStorePort

class InMemoryEventStore(EventStorePort):
    def __init__(self) -> None:
        self._events: list[DomainEvent] = []

    async def append(self, events: list[DomainEvent], actor_metadata: dict) -> None:
        self._events.extend(events)

    async def load(self, aggregate_id: UUID, aggregate_type: str) -> list[DomainEvent]:
        return [e for e in self._events if e.aggregate_id == aggregate_id and e.aggregate_type == aggregate_type]

    async def load_all_since(self, since_version: int, aggregate_type: str) -> list[DomainEvent]:
        return [e for e in self._events if e.aggregate_type == aggregate_type and e.event_version >= since_version]

    async def get_audit_log(self, filters: dict) -> list[dict]:
        return [e.to_dict() for e in self._events]

    async def list_events(self, event_type: str | None = None) -> list[DomainEvent]:
        if event_type is None:
            return list(self._events)
        return [event for event in self._events if event.event_type == event_type]


class PostgresEventStore(InMemoryEventStore):
    async def append(self, events: list[DomainEvent], actor_metadata: dict) -> None:
        raise NotImplementedError("Postgres-backed persistence adapter to be implemented")

    async def load(self, aggregate_id: UUID, aggregate_type: str) -> list[DomainEvent]:
        raise NotImplementedError("Postgres-backed persistence adapter to be implemented")

    async def load_all_since(self, since_version: int, aggregate_type: str) -> list[DomainEvent]:
        raise NotImplementedError("Postgres-backed persistence adapter to be implemented")

    async def get_audit_log(self, filters: dict) -> list[dict]:
        raise NotImplementedError("Postgres-backed persistence adapter to be implemented")

    async def list_events(self, event_type: str | None = None) -> list[DomainEvent]:
        raise NotImplementedError("Postgres-backed persistence adapter to be implemented")
