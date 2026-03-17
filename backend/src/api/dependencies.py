from infrastructure.event_store.postgres_event_store import InMemoryEventStore

_event_store = InMemoryEventStore()


def get_current_user() -> dict[str, str]:
    return {"id": "00000000-0000-0000-0000-000000000001"}


def get_event_store() -> InMemoryEventStore:
    return _event_store
