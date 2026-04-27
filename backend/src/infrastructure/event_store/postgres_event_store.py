from __future__ import annotations

from dataclasses import is_dataclass
from dataclasses import fields
from datetime import date, datetime
from decimal import Decimal
from typing import Any, get_args, get_origin
from uuid import UUID

from sqlalchemy import select

from application.common import JournalEntryStatus
from application.ports.event_store_port import EventStorePort
from domain.ledger.aggregates import ChartOfAccountsAggregate, JournalEntryAggregate
from domain.ledger.events import AccountCreated, JournalEntryCreated, JournalEntryLineData, JournalEntryPosted, JournalEntryVoided
from domain.shared.base_event import DomainEvent
from infrastructure.database.models.auth_models import LegalEntityModel
from infrastructure.database.models.event_store_model import DomainEventRecord
from infrastructure.database.models.ledger_models import AccountReadModel, JournalEntryReadModel, JournalLineReadModel


EVENT_TYPES: dict[str, type[DomainEvent]] = {
    'JournalEntryCreated': JournalEntryCreated,
    'JournalEntryPosted': JournalEntryPosted,
    'JournalEntryVoided': JournalEntryVoided,
    'AccountCreated': AccountCreated,
}

ACCOUNTING_STREAM_NAMESPACE = 'accounting'
ACCOUNTING_AGGREGATE_TYPES = {'JournalEntry', 'ChartOfAccounts'}


class PostgresEventStore(EventStorePort):
    def __init__(self, db) -> None:
        self._db = db

    async def append(self, events: list[DomainEvent], actor_metadata: dict) -> None:
        if not events:
            return
        async with self._db.session() as session:
            for event in events:
                self._validate_accounting_event(event.aggregate_type)
                session.add(
                    DomainEventRecord(
                        id=str(event.event_id),
                        org_id=str(actor_metadata.get('org_id') or ''),
                        entity_id=str(getattr(event, 'entity_id', '')) or None,
                        aggregate_id=str(event.aggregate_id),
                        aggregate_type=self._to_stream_aggregate_type(event.aggregate_type),
                        event_type=event.event_type,
                        event_version=event.event_version,
                        payload=self._serialize_event(event),
                        metadata_json=self._jsonify(actor_metadata),
                        occurred_at=event.occurred_at,
                        correlation_id=str(actor_metadata.get('correlation_id') or ''),
                        causation_id=str(actor_metadata.get('causation_id') or ''),
                        stream_namespace=ACCOUNTING_STREAM_NAMESPACE,
                        stream_metadata={
                            'retention_policy': 'financial-record-retention',
                            'replay_policy': 'accounting-only',
                        },
                    )
                )
            await session.commit()
        await self.project(events)

    async def load(self, aggregate_id: UUID, aggregate_type: str) -> list[DomainEvent]:
        self._validate_accounting_event(aggregate_type)
        async with self._db.session() as session:
            rows = await session.execute(
                select(DomainEventRecord)
                .where(DomainEventRecord.aggregate_id == str(aggregate_id))
                .where(DomainEventRecord.stream_namespace == ACCOUNTING_STREAM_NAMESPACE)
                .where(DomainEventRecord.aggregate_type == self._to_stream_aggregate_type(aggregate_type))
                .order_by(DomainEventRecord.occurred_at.asc())
            )
            return [self._deserialize_event(row.payload) for row in rows.scalars().all()]

    async def load_all_since(self, since_version: int, aggregate_type: str) -> list[DomainEvent]:
        self._validate_accounting_event(aggregate_type)
        async with self._db.session() as session:
            rows = await session.execute(
                select(DomainEventRecord)
                .where(DomainEventRecord.stream_namespace == ACCOUNTING_STREAM_NAMESPACE)
                .where(DomainEventRecord.aggregate_type == self._to_stream_aggregate_type(aggregate_type))
                .where(DomainEventRecord.event_version >= since_version)
                .order_by(DomainEventRecord.occurred_at.asc())
            )
            return [self._deserialize_event(row.payload) for row in rows.scalars().all()]

    async def get_audit_log(self, filters: dict) -> list[dict]:
        async with self._db.session() as session:
            stmt = (
                select(DomainEventRecord)
                .where(DomainEventRecord.stream_namespace == ACCOUNTING_STREAM_NAMESPACE)
                .order_by(DomainEventRecord.occurred_at.desc())
            )
            if aggregate_id := filters.get('aggregate_id'):
                stmt = stmt.where(DomainEventRecord.aggregate_id == aggregate_id)
            rows = await session.execute(stmt)
            return [
                {
                    'id': row.id,
                    'aggregate_id': row.aggregate_id,
                    'aggregate_type': self._from_stream_aggregate_type(row.aggregate_type),
                    'event_type': row.event_type,
                    'occurred_at': row.occurred_at.isoformat(),
                    'actor_id': row.metadata_json.get('actor_id', ''),
                    'actor_name': row.metadata_json.get('actor_name') or row.metadata_json.get('email', ''),
                    'payload': row.payload,
                }
                for row in rows.scalars().all()
            ]

    async def replay(self, aggregate_id: str, aggregate_type: str) -> dict[str, Any]:
        self._validate_accounting_event(aggregate_type)
        normalized_aggregate_type = self._from_stream_aggregate_type(aggregate_type)
        events = await self.load(UUID(aggregate_id), normalized_aggregate_type)
        if normalized_aggregate_type == 'JournalEntry':
            aggregate = JournalEntryAggregate.reconstitute(events)
            return {
                'aggregate_id': str(aggregate.aggregate_id),
                'aggregate_type': normalized_aggregate_type,
                'status': aggregate.status,
                'description': aggregate.description,
                'entry_date': aggregate.entry_date.isoformat() if aggregate.entry_date else None,
                'line_count': len(aggregate.lines),
            }
        if normalized_aggregate_type == 'ChartOfAccounts':
            aggregate = ChartOfAccountsAggregate.reconstitute(events)
            return {
                'aggregate_id': str(aggregate.aggregate_id),
                'aggregate_type': normalized_aggregate_type,
                'accounts': aggregate.accounts,
            }
        return {'aggregate_id': aggregate_id, 'aggregate_type': normalized_aggregate_type, 'event_count': len(events)}

    @staticmethod
    def _to_stream_aggregate_type(aggregate_type: str) -> str:
        return aggregate_type if aggregate_type.startswith(f'{ACCOUNTING_STREAM_NAMESPACE}.') else f'{ACCOUNTING_STREAM_NAMESPACE}.{aggregate_type}'

    @staticmethod
    def _from_stream_aggregate_type(stream_aggregate_type: str) -> str:
        prefix = f'{ACCOUNTING_STREAM_NAMESPACE}.'
        return stream_aggregate_type[len(prefix) :] if stream_aggregate_type.startswith(prefix) else stream_aggregate_type

    @staticmethod
    def _validate_accounting_event(aggregate_type: str) -> None:
        aggregate_root = PostgresEventStore._from_stream_aggregate_type(aggregate_type)
        if aggregate_root not in ACCOUNTING_AGGREGATE_TYPES:
            raise ValueError(
                f'Unsupported aggregate_type "{aggregate_type}" for accounting event store. '
                'Collaboration events must be persisted in the collaboration store.'
            )

    async def project(self, events: list[DomainEvent]) -> None:
        async with self._db.session() as session:
            for event in events:
                entity_id = str(getattr(event, 'entity_id', '')) or None
                org_id = ''
                if entity_id:
                    entity = await session.get(LegalEntityModel, entity_id)
                    org_id = entity.org_id if entity else ''
                if isinstance(event, AccountCreated):
                    session.add(
                        AccountReadModel(
                            id=f'{event.entity_id}:{event.account_code}',
                            org_id=org_id,
                            entity_id=str(event.entity_id),
                            code=event.account_code,
                            name=event.account_name,
                            type=event.account_type,
                            parent_code=event.parent_code,
                        )
                    )
                elif isinstance(event, JournalEntryCreated):
                    lines: list[JournalEntryLineData]
                    if event.payload_version >= 2 and event.lines:
                        lines = event.lines
                    else:
                        if not (event.debit_account and event.credit_account and event.amount is not None):
                            raise ValueError('Invalid JournalEntryCreated payload: missing line data')
                        lines = [
                            JournalEntryLineData(
                                account_id=None,
                                account_code=event.debit_account,
                                debit=event.amount,
                                credit=Decimal('0'),
                            ),
                            JournalEntryLineData(
                                account_id=None,
                                account_code=event.credit_account,
                                debit=Decimal('0'),
                                credit=event.amount,
                            ),
                        ]

                    total_amount = sum((line.debit for line in lines), Decimal('0'))
                    entry = JournalEntryReadModel(
                        id=str(event.aggregate_id),
                        org_id=org_id,
                        entity_id=str(event.entity_id),
                        entry_date=event.entry_date,
                        description=event.description,
                        status=JournalEntryStatus.DRAFT,
                        total_amount=total_amount,
                        currency=event.currency,
                        reference=event.reference,
                        created_by=str(event.created_by),
                    )
                    session.add(entry)
                    for idx, line in enumerate(lines, start=1):
                        account = await session.get(AccountReadModel, f'{event.entity_id}:{line.account_code}')
                        session.add(
                            JournalLineReadModel(
                                id=f'{event.aggregate_id}:{idx}',
                                org_id=org_id,
                                entity_id=str(event.entity_id),
                                entry_id=str(event.aggregate_id),
                                account_code=line.account_code,
                                account_name=account.name if account else line.account_code,
                                description=line.memo or event.description,
                                debit=line.debit,
                                credit=line.credit,
                            )
                        )
                        if account:
                            account.balance = (account.balance or Decimal('0')) + line.debit - line.credit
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
        if value is None:
            return None

        origin = get_origin(annotation)
        args = get_args(annotation)

        if origin is list:
            item_type = args[0] if args else Any
            return [PostgresEventStore._restore_value(item, item_type) for item in value]

        if origin is dict:
            return dict(value)

        if origin is not None and type(None) in args:
            real_type = next((arg for arg in args if arg is not type(None)), Any)
            return PostgresEventStore._restore_value(value, real_type)

        if isinstance(annotation, type) and is_dataclass(annotation):
            kwargs = {
                field.name: PostgresEventStore._restore_value(value.get(field.name), field.type)
                for field in fields(annotation)
            }
            return annotation(**kwargs)

        annotation_str = str(annotation)
        if annotation is UUID or 'UUID' in annotation_str:
            return UUID(value)
        if annotation is Decimal or 'Decimal' in annotation_str:
            return Decimal(str(value))
        if annotation is datetime or annotation_str in {"<class 'datetime.datetime'>", 'datetime'}:
            return datetime.fromisoformat(value)
        if annotation is date or annotation_str in {"<class 'datetime.date'>", 'date'}:
            return date.fromisoformat(value)
        return value
