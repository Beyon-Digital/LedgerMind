from __future__ import annotations

from uuid import UUID

from sqlalchemy import delete

from application.common import AccountType
from application.ports.event_store_port import EventStorePort
from domain.ledger.aggregates import ChartOfAccountsAggregate, JournalEntryAggregate, JournalLine
from domain.ledger.commands import CreateJournalEntry


class CreateJournalEntryHandler:
    def __init__(self, event_store: EventStorePort):
        self.event_store = event_store

    async def handle(self, command: CreateJournalEntry) -> str:
        aggregate = JournalEntryAggregate()
        aggregate.create(
            entry_date=command.entry_date,
            description=command.description,
            lines=[
                JournalLine(
                    account_id=line.account_id,
                    account_code=line.account_code,
                    debit=line.debit,
                    credit=line.credit,
                    memo=line.memo,
                    tax_metadata=line.tax_metadata,
                )
                for line in command.lines
            ],
            currency=command.currency,
            created_by=command.created_by,
            entity_id=command.entity_id,
            reference=command.reference,
        )
        await self.event_store.append(aggregate.get_uncommitted_events(), {'actor_id': str(command.created_by)})
        aggregate.mark_events_as_committed()
        return str(aggregate.aggregate_id)


class PostJournalEntryHandler:
    def __init__(self, event_store: EventStorePort):
        self.event_store = event_store

    async def handle(self, entry_id: str, actor_id: str) -> str:
        events = await self.event_store.load(UUID(entry_id), 'JournalEntry')
        aggregate = JournalEntryAggregate.reconstitute(events)
        aggregate.post(UUID(actor_id))
        await self.event_store.append(aggregate.get_uncommitted_events(), {'actor_id': actor_id})
        aggregate.mark_events_as_committed()
        return entry_id


class VoidJournalEntryHandler:
    def __init__(self, event_store: EventStorePort):
        self.event_store = event_store

    async def handle(self, entry_id: str, actor_id: str, reason: str) -> str:
        events = await self.event_store.load(UUID(entry_id), 'JournalEntry')
        aggregate = JournalEntryAggregate.reconstitute(events)
        aggregate.void(UUID(actor_id), reason)
        await self.event_store.append(aggregate.get_uncommitted_events(), {'actor_id': actor_id})
        aggregate.mark_events_as_committed()
        return entry_id


class CreateAccountHandler:
    def __init__(self, event_store: EventStorePort):
        self.event_store = event_store

    async def handle(self, *, entity_id: str, code: str, name: str, account_type: str, parent_code: str | None, actor_id: str) -> str:
        aggregate = ChartOfAccountsAggregate()
        aggregate.add_account(code, name, account_type, parent_code, UUID(entity_id), UUID(actor_id))
        await self.event_store.append(aggregate.get_uncommitted_events(), {'actor_id': actor_id})
        aggregate.mark_events_as_committed()
        return code
