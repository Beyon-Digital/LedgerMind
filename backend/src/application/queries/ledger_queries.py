from decimal import Decimal

from domain.ledger.events import JournalEntryCreated
from application.ports.event_store_port import EventStorePort


class GetLedgerBalanceQueryHandler:
    def __init__(self, event_store: EventStorePort):
        self.event_store = event_store

    async def handle(self, query: dict) -> dict:
        currency = query.get("currency", "USD")
        events = await self.event_store.list_events("JournalEntryCreated")
        total = sum(
            (event.amount for event in events if isinstance(event, JournalEntryCreated) and event.currency == currency),
            Decimal("0"),
        )
        return {"balance": str(total), "currency": currency}
