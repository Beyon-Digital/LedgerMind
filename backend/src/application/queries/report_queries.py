from decimal import Decimal

from application.ports.event_store_port import EventStorePort
from domain.ledger.events import JournalEntryCreated


class GetFinancialReportQueryHandler:
    def __init__(self, event_store: EventStorePort):
        self.event_store = event_store

    async def handle(self, query: dict) -> dict:
        currency = query.get("currency", "USD")
        events = await self.event_store.list_events("JournalEntryCreated")
        entries = [
            event
            for event in events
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
