from __future__ import annotations

import pytest
import pytest_asyncio
from datetime import date
from decimal import Decimal
from uuid import UUID, uuid4

from application.commands.ledger_commands import CreateJournalEntryHandler
from domain.ledger.aggregates import JournalEntryAggregate
from domain.ledger.commands import CreateJournalEntry
from domain.shared.base_event import DomainEvent
from application.ports.event_store_port import EventStorePort


class InMemoryEventStore(EventStorePort):
    """Simple in-memory event store for testing."""

    def __init__(self) -> None:
        self._store: dict[UUID, list[DomainEvent]] = {}
        self.appended: list[DomainEvent] = []

    async def append(self, events: list[DomainEvent], actor_metadata: dict) -> None:
        self.appended.extend(events)
        for event in events:
            bucket = self._store.setdefault(event.aggregate_id, [])
            bucket.append(event)

    async def load(self, aggregate_id: UUID, aggregate_type: str) -> list[DomainEvent]:
        return list(self._store.get(aggregate_id, []))

    async def load_all_since(self, since_version: int, aggregate_type: str) -> list[DomainEvent]:
        return []

    async def get_audit_log(self, filters: dict) -> list[dict]:
        return []


def _make_command(**overrides) -> CreateJournalEntry:
    defaults: dict = {
        "entry_date": date(2025, 1, 15),
        "description": "Test entry",
        "debit_account": "10000",
        "credit_account": "30000",
        "amount": Decimal("500.00"),
        "currency": "AUD",
        "created_by": uuid4(),
        "entity_id": uuid4(),
        "reference": None,
    }
    defaults.update(overrides)
    return CreateJournalEntry(**defaults)


@pytest.mark.asyncio
async def test_happy_path_returns_aggregate_id_string() -> None:
    store = InMemoryEventStore()
    handler = CreateJournalEntryHandler(event_store=store)
    command = _make_command()

    result = await handler.handle(command)

    assert isinstance(result, str)
    # Must be a valid UUID string
    UUID(result)


@pytest.mark.asyncio
async def test_happy_path_events_appended_to_store() -> None:
    store = InMemoryEventStore()
    handler = CreateJournalEntryHandler(event_store=store)
    command = _make_command()

    await handler.handle(command)

    assert len(store.appended) == 1
    event = store.appended[0]
    assert event.event_type == "JournalEntryCreated"


@pytest.mark.asyncio
async def test_duplicate_aggregate_raises_value_error() -> None:
    """
    Reconstitute an aggregate from existing events and verify that calling
    create() again raises ValueError (aggregate already created / status != NEW).
    """
    # Build an aggregate and capture its events
    existing = JournalEntryAggregate()
    existing.create(
        entry_date=date(2025, 1, 15),
        description="Original entry",
        debit_account="10000",
        credit_account="30000",
        amount=Decimal("100.00"),
        currency="AUD",
        created_by=uuid4(),
        entity_id=uuid4(),
    )
    events = existing.get_uncommitted_events()

    # Store the events in the in-memory store
    store = InMemoryEventStore()
    await store.append(events, {"actor_id": "test"})

    # Reconstitute from stored events
    loaded_events = await store.load(existing.aggregate_id, "JournalEntry")
    reconstituted = JournalEntryAggregate.reconstitute(loaded_events)

    # Calling create() on an already-created aggregate must raise ValueError
    with pytest.raises(ValueError, match="Already created"):
        reconstituted.create(
            entry_date=date(2025, 2, 1),
            description="Duplicate",
            debit_account="10000",
            credit_account="30000",
            amount=Decimal("200.00"),
            currency="AUD",
            created_by=uuid4(),
            entity_id=uuid4(),
        )


@pytest.mark.asyncio
async def test_event_store_append_called_with_events() -> None:
    """Verify that event_store.append receives the uncommitted events."""
    store = InMemoryEventStore()
    handler = CreateJournalEntryHandler(event_store=store)

    await handler.handle(_make_command(description="Append check"))

    assert len(store.appended) >= 1
    assert store.appended[0].aggregate_type == "JournalEntry"
