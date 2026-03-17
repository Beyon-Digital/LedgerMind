from decimal import Decimal

from domain.ledger.events import JournalEntryCreated
from infrastructure.event_store.postgres_event_store import InMemoryEventStore


class GetFinancialReportQueryHandler:
    def __init__(self, event_store: InMemoryEventStore):
        self.event_store = event_store

    async def handle(self, query: dict) -> dict:
        currency = query.get("currency", "USD")
        entries = [
            event
            for event in self.event_store._events
            if isinstance(event, JournalEntryCreated) and event.currency == currency
        ]
        debit_total = sum((event.amount for event in entries), Decimal("0"))
        credit_total = debit_total
        return {
            "currency": currency,
            "entry_count": len(entries),
            "debit_total": str(debit_total),
            "credit_total": str(credit_total),
        }
