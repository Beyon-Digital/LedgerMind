from domain.ledger.commands import CreateJournalEntry
from domain.ledger.aggregates import JournalEntryAggregate
from application.ports.event_store_port import EventStorePort

class CreateJournalEntryHandler:
    def __init__(self, event_store: EventStorePort):
        self.event_store = event_store

    async def handle(self, command: CreateJournalEntry) -> str:
        aggregate = JournalEntryAggregate()
        aggregate.create(
            entry_date=command.entry_date,
            description=command.description,
            debit_account=command.debit_account,
            credit_account=command.credit_account,
            amount=command.amount,
            currency=command.currency,
            created_by=command.created_by,
            entity_id=command.entity_id,
            reference=command.reference,
        )
        await self.event_store.append(aggregate.get_uncommitted_events(), {"actor_id": str(command.created_by)})
        aggregate.mark_events_as_committed()
        return str(aggregate.aggregate_id)
