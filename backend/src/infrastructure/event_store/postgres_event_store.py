from __future__ import annotations

from dataclasses import fields
from datetime import date, datetime
from decimal import Decimal
from typing import Any
from uuid import UUID

from sqlalchemy import select

from application.common import JournalEntryStatus
from application.ports.event_store_port import EventStorePort
from domain.ledger.aggregates import ChartOfAccountsAggregate, JournalEntryAggregate
from domain.ledger.events import AccountCreated, JournalEntryCreated, JournalEntryPosted, JournalEntryVoided
from domain.shared.base_event import DomainEvent
from infrastructure.database.models.event_store_model import DomainEventRecord
from infrastructure.database.models.ledger_models import AccountReadModel, JournalEntryReadModel, JournalLineReadModel


EVENT_TYPES: dict[str, type[DomainEvent]] = {
    'JournalEntryCreated': JournalEntryCreated,
    'JournalEntryPosted': JournalEntryPosted,
    'JournalEntryVoided': JournalEntryVoided,
    'AccountCreated': AccountCreated,
}


class PostgresEventStore(EventStorePort):
    def __init__(self, db) -> None:
        self._db = db

    async def append(self, events: list[DomainEvent], actor_metadata: dict) -> None:
        if not events:
            return
        async with self._db.session() as session:
            for event in events:
                session.add(
                    DomainEventRecord(
                        id=str(event.event_id),
                        aggregate_id=str(event.aggregate_id),
                        aggregate_type=event.aggregate_type,
                        event_type=event.event_type,
                        event_version=event.event_version,
                        payload=self._serialize_event(event),
                        metadata_json=self._jsonify(actor_metadata),
                        occurred_at=event.occurred_at,
                        correlation_id=str(actor_metadata.get('correlation_id') or ''),
                        causation_id=str(actor_metadata.get('causation_id') or ''),
                    )
                )
            await session.commit()
        await self.project(events)

    async def load(self, aggregate_id: UUID, aggregate_type: str) -> list[DomainEvent]:
        async with self._db.session() as session:
            rows = await session.execute(
                select(DomainEventRecord)
                .where(DomainEventRecord.aggregate_id == str(aggregate_id))
                .where(DomainEventRecord.aggregate_type == aggregate_type)
                .order_by(DomainEventRecord.occurred_at.asc())
            )
            return [self._deserialize_event(row.payload) for row in rows.scalars().all()]

    async def load_all_since(self, since_version: int, aggregate_type: str) -> list[DomainEvent]:
        async with self._db.session() as session:
            rows = await session.execute(
                select(DomainEventRecord)
                .where(DomainEventRecord.aggregate_type == aggregate_type)
                .where(DomainEventRecord.event_version >= since_version)
                .order_by(DomainEventRecord.occurred_at.asc())
            )
            return [self._deserialize_event(row.payload) for row in rows.scalars().all()]

    async def get_audit_log(self, filters: dict) -> list[dict]:
        async with self._db.session() as session:
            stmt = select(DomainEventRecord).order_by(DomainEventRecord.occurred_at.desc())
            if aggregate_id := filters.get('aggregate_id'):
                stmt = stmt.where(DomainEventRecord.aggregate_id == aggregate_id)
            rows = await session.execute(stmt)
            return [
                {
                    'id': row.id,
                    'aggregate_id': row.aggregate_id,
                    'aggregate_type': row.aggregate_type,
                    'event_type': row.event_type,
                    'occurred_at': row.occurred_at.isoformat(),
                    'actor_id': row.metadata_json.get('actor_id', ''),
                    'actor_name': row.metadata_json.get('actor_name') or row.metadata_json.get('email', ''),
                    'payload': row.payload,
                }
                for row in rows.scalars().all()
            ]

    async def replay(self, aggregate_id: str, aggregate_type: str) -> dict[str, Any]:
        events = await self.load(UUID(aggregate_id), aggregate_type)
        if aggregate_type == 'JournalEntry':
            aggregate = JournalEntryAggregate.reconstitute(events)
            return {
                'aggregate_id': str(aggregate.aggregate_id),
                'aggregate_type': aggregate_type,
                'status': aggregate.status,
                'description': aggregate.description,
                'entry_date': aggregate.entry_date.isoformat() if aggregate.entry_date else None,
                'line_count': len(aggregate.lines),
            }
        if aggregate_type == 'ChartOfAccounts':
            aggregate = ChartOfAccountsAggregate.reconstitute(events)
            return {
                'aggregate_id': str(aggregate.aggregate_id),
                'aggregate_type': aggregate_type,
                'accounts': aggregate.accounts,
            }
        return {'aggregate_id': aggregate_id, 'aggregate_type': aggregate_type, 'event_count': len(events)}

    async def project(self, events: list[DomainEvent]) -> None:
        async with self._db.session() as session:
            for event in events:
                if isinstance(event, AccountCreated):
                    session.add(
                        AccountReadModel(
                            id=f'{event.entity_id}:{event.account_code}',
                            entity_id=str(event.entity_id),
                            code=event.account_code,
                            name=event.account_name,
                            type=event.account_type,
                            parent_code=event.parent_code,
                        )
                    )
                elif isinstance(event, JournalEntryCreated):
                    entry = JournalEntryReadModel(
                        id=str(event.aggregate_id),
                        entity_id=str(event.entity_id),
                        entry_date=event.entry_date,
                        description=event.description,
                        status=JournalEntryStatus.DRAFT,
                        total_amount=event.amount,
                        currency=event.currency,
                        reference=event.reference,
                        created_by=str(event.created_by),
                    )
                    session.add(entry)
                    debit_account = await session.get(AccountReadModel, f'{event.entity_id}:{event.debit_account}')
                    credit_account = await session.get(AccountReadModel, f'{event.entity_id}:{event.credit_account}')
                    session.add_all([
                        JournalLineReadModel(
                            id=f'{event.aggregate_id}:1',
                            entry_id=str(event.aggregate_id),
                            account_code=event.debit_account,
                            account_name=debit_account.name if debit_account else event.debit_account,
                            description=event.description,
                            debit=event.amount,
                            credit=Decimal('0'),
                        ),
                        JournalLineReadModel(
                            id=f'{event.aggregate_id}:2',
                            entry_id=str(event.aggregate_id),
                            account_code=event.credit_account,
                            account_name=credit_account.name if credit_account else event.credit_account,
                            description=event.description,
                            debit=Decimal('0'),
                            credit=event.amount,
                        ),
                    ])
                    if debit_account:
                        debit_account.balance = (debit_account.balance or Decimal('0')) + event.amount
                    if credit_account:
                        credit_account.balance = (credit_account.balance or Decimal('0')) - event.amount
                elif isinstance(event, JournalEntryPosted):
                    entry = await session.get(JournalEntryReadModel, str(event.aggregate_id))
                    if entry:
                        entry.status = JournalEntryStatus.POSTED
                elif isinstance(event, JournalEntryVoided):
                    entry = await session.get(JournalEntryReadModel, str(event.aggregate_id))
                    if entry:
                        entry.status = JournalEntryStatus.VOIDED
            await session.commit()

    @staticmethod
    def _serialize_event(event: DomainEvent) -> dict[str, Any]:
        return {field.name: PostgresEventStore._jsonify(getattr(event, field.name)) for field in fields(event)}

    @staticmethod
    def _deserialize_event(payload: dict[str, Any]) -> DomainEvent:
        event_type = payload['event_type']
        event_class = EVENT_TYPES[event_type]
        kwargs = {}
        for field in fields(event_class):
            value = payload[field.name]
            kwargs[field.name] = PostgresEventStore._restore_value(value, field.type)
        return event_class(**kwargs)

    @staticmethod
    def _jsonify(value: Any) -> Any:
        if isinstance(value, UUID):
            return str(value)
        if isinstance(value, Decimal):
            return str(value)
        if isinstance(value, (datetime, date)):
            return value.isoformat()
        if isinstance(value, dict):
            return {k: PostgresEventStore._jsonify(v) for k, v in value.items()}
        if isinstance(value, list):
            return [PostgresEventStore._jsonify(v) for v in value]
        return value

    @staticmethod
    def _restore_value(value: Any, annotation: Any) -> Any:
        annotation_str = str(annotation)
        if value is None:
            return None
        if annotation is UUID or 'UUID' in annotation_str:
            return UUID(value)
        if annotation is Decimal or 'Decimal' in annotation_str:
            return Decimal(str(value))
        if annotation is datetime or annotation_str in {"<class 'datetime.datetime'>", 'datetime'}:
            return datetime.fromisoformat(value)
        if annotation is date or annotation_str in {"<class 'datetime.date'>", 'date'}:
            return date.fromisoformat(value)
        return value
