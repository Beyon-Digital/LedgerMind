from decimal import Decimal

from domain.ledger.events import JournalEntryCreated
from infrastructure.event_store.postgres_event_store import InMemoryEventStore


class GetLedgerBalanceQueryHandler:
    def __init__(self, event_store: InMemoryEventStore):
        self.event_store = event_store

    async def handle(self, query: dict) -> dict:
        currency = query.get("currency", "USD")
        total = sum(
            (event.amount for event in self.event_store._events if isinstance(event, JournalEntryCreated) and event.currency == currency),
            Decimal("0"),
        )
        return {"balance": str(total), "currency": currency}
