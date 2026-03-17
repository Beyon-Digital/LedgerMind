from uuid import UUID, uuid4
from .base_event import DomainEvent


class AggregateRoot:
    def __init__(self, aggregate_id: UUID | None = None):
        self.aggregate_id: UUID = aggregate_id or uuid4()
        self._version: int = 0
        self._uncommitted_events: list[DomainEvent] = []

    def _apply(self, event: DomainEvent) -> None:
        handler_name = f"_on_{event.event_type.lower()}"
        handler = getattr(self, handler_name, None)
        if handler:
            handler(event)
        self._version += 1

    def _record(self, event: DomainEvent) -> None:
        self._apply(event)
        self._uncommitted_events.append(event)

    def get_uncommitted_events(self) -> list[DomainEvent]:
        return list(self._uncommitted_events)

    def mark_events_as_committed(self) -> None:
        self._uncommitted_events.clear()

    @classmethod
    def reconstitute(cls, events: list[DomainEvent]) -> "AggregateRoot":
        instance = cls.__new__(cls)
        aggregate_id = events[0].aggregate_id if events else None
        AggregateRoot.__init__(instance, aggregate_id=aggregate_id)
        for event in events:
            instance._apply(event)
        return instance
