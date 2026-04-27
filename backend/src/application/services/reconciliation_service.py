from __future__ import annotations

import logging
from datetime import UTC, date, datetime, timedelta
from decimal import Decimal
from uuid import uuid4

from sqlalchemy import func, select

from domain.reconciliation.aggregates import ReconciliationAggregate
from infrastructure.database.models.reconciliation_models import BankConnectionModel, BankTransactionModel

logger = logging.getLogger(__name__)


class ReconciliationService:
    def __init__(self, db) -> None:
        self._db = db

    async def list_connections(self, org_id: str, entity_id: str) -> list[dict]:
        async with self._db.session() as session:
            rows = (await session.execute(select(BankConnectionModel).where(BankConnectionModel.org_id == org_id, BankConnectionModel.entity_id == entity_id).order_by(BankConnectionModel.created_at.desc()))).scalars().all()
            return [self._serialize_connection(row) for row in rows]

    async def connect_bank(self, org_id: str, entity_id: str, provider: str = 'plaid-sandbox') -> dict:
        async with self._db.session() as session:
            connection = BankConnectionModel(id=str(uuid4()), org_id=org_id, entity_id=entity_id, provider=provider, status='CONNECTED', last_sync_at=datetime.now(UTC))
            session.add(connection)
            await session.flush()
            for offset, amount in enumerate([Decimal('8500.00'), Decimal('-3200.00'), Decimal('-1450.00')], start=1):
                session.add(BankTransactionModel(
                    id=str(uuid4()),
                    org_id=org_id,
                    entity_id=entity_id,
                    bank_connection_id=connection.id,
                    date=date.today() - timedelta(days=offset),
                    description=['Payment from Client XYZ', 'Office Rent Payment', 'Supplier Payment - Parts Co'][offset - 1],
                    amount=amount,
                    currency='USD',
                    category=None,
                    reconciliation_status='UNMATCHED',
                ))
            await session.commit()
            await session.refresh(connection)
            return self._serialize_connection(connection)

    async def sync_transactions(self, org_id: str, entity_id: str) -> dict:
        async with self._db.session() as session:
            connection = (await session.execute(select(BankConnectionModel).where(BankConnectionModel.org_id == org_id, BankConnectionModel.entity_id == entity_id).order_by(BankConnectionModel.created_at.desc()))).scalar_one_or_none()
            if connection is None:
                logger.info('sync_transactions: no bank connection for entity %s, skipping', entity_id)
                return {'imported': 0, 'connectionId': None}
            transaction = BankTransactionModel(
                id=str(uuid4()),
                org_id=org_id,
                entity_id=entity_id,
                bank_connection_id=connection.id,
                date=date.today(),
                description='Plaid sandbox sync transaction',
                amount=Decimal('199.99'),
                currency='USD',
                category='Operations',
                reconciliation_status='UNMATCHED',
            )
            session.add(transaction)
            connection.last_sync_at = datetime.now(UTC)
            await session.commit()
            return {'imported': 1, 'connectionId': connection.id}

    async def list_transactions(self, org_id: str, entity_id: str) -> list[dict]:
        async with self._db.session() as session:
            rows = (await session.execute(select(BankTransactionModel).where(BankTransactionModel.org_id == org_id, BankTransactionModel.entity_id == entity_id).order_by(BankTransactionModel.date.desc(), BankTransactionModel.created_at.desc()))).scalars().all()
            return [self._serialize_transaction(row) for row in rows]

    async def match_transaction(self, org_id: str, transaction_id: str, journal_entry_id: str, category: str | None = None) -> dict:
        async with self._db.session() as session:
            row = (await session.execute(select(BankTransactionModel).where(BankTransactionModel.id == transaction_id, BankTransactionModel.org_id == org_id))).scalar_one_or_none()
            if row is None:
                raise ValueError('Transaction not found')
            if row.reconciliation_status != 'UNMATCHED':
                raise ValueError('Only unmatched transactions can be matched')
            aggregate = ReconciliationAggregate(unmatched_transaction_ids={transaction_id})
            aggregate.match(transaction_id)
            row.reconciliation_status = 'MATCHED'
            row.matched_entry_id = journal_entry_id
            row.category = category or row.category
            row.updated_at = datetime.now(UTC)
            await session.commit()
            await session.refresh(row)
            return self._serialize_transaction(row)

    async def reconcile_transaction(self, org_id: str, transaction_id: str) -> dict:
        async with self._db.session() as session:
            row = (await session.execute(select(BankTransactionModel).where(BankTransactionModel.id == transaction_id, BankTransactionModel.org_id == org_id))).scalar_one_or_none()
            if row is None:
                raise ValueError('Transaction not found')
            if row.reconciliation_status != 'MATCHED':
                raise ValueError('Only matched transactions can be reconciled')
            row.reconciliation_status = 'RECONCILED'
            row.updated_at = datetime.now(UTC)
            await session.commit()
            await session.refresh(row)
            return self._serialize_transaction(row)

    async def summary(self, org_id: str, entity_id: str) -> dict:
        async with self._db.session() as session:
            rows = (await session.execute(select(BankTransactionModel.reconciliation_status, func.count()).where(BankTransactionModel.org_id == org_id, BankTransactionModel.entity_id == entity_id).group_by(BankTransactionModel.reconciliation_status))).all()
            counts = {'UNMATCHED': 0, 'MATCHED': 0, 'RECONCILED': 0}
            for status, count in rows:
                counts[status] = count
            return counts

    def _serialize_connection(self, row: BankConnectionModel) -> dict:
        return {
            'id': row.id,
            'entityId': row.entity_id,
            'provider': row.provider,
            'status': row.status,
            'lastSyncAt': row.last_sync_at.isoformat() if row.last_sync_at else None,
        }

    def _serialize_transaction(self, row: BankTransactionModel) -> dict:
        return {
            'id': row.id,
            'date': row.date.isoformat(),
            'description': row.description,
            'amount': {'amount': f'{Decimal(str(row.amount or 0)):.2f}', 'currency': row.currency},
            'category': row.category,
            'reconciliationStatus': row.reconciliation_status,
            'matchedEntryId': row.matched_entry_id,
        }
