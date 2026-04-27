from __future__ import annotations

from decimal import Decimal

from sqlalchemy import select
from sqlalchemy.orm import selectinload

from infrastructure.database.models.ledger_models import AccountReadModel, JournalEntryReadModel


class GetLedgerBalanceQueryHandler:
    def __init__(self, db) -> None:
        self._db = db

    async def handle(self, query: dict) -> dict:
        org_id = query['org_id']
        entity_id = query['entity_id']
        async with self._db.session() as session:
            rows = (await session.execute(select(AccountReadModel).where(AccountReadModel.org_id == org_id, AccountReadModel.entity_id == entity_id))).scalars().all()
            total = sum((Decimal(str(row.balance or 0)) for row in rows), Decimal('0'))
            return {'balance': str(total), 'currency': query.get('currency', 'USD')}


class ListAccountsQueryHandler:
    def __init__(self, db) -> None:
        self._db = db

    async def handle(self, org_id: str, entity_id: str) -> list[dict]:
        async with self._db.session() as session:
            rows = (await session.execute(select(AccountReadModel).where(AccountReadModel.org_id == org_id, AccountReadModel.entity_id == entity_id).order_by(AccountReadModel.code.asc()))).scalars().all()
            return [
                {
                    'code': row.code,
                    'name': row.name,
                    'type': row.type,
                    'parentCode': row.parent_code,
                    'balance': {'amount': f'{Decimal(str(row.balance or 0)):.2f}', 'currency': row.currency},
                }
                for row in rows
            ]


class ListJournalEntriesQueryHandler:
    def __init__(self, db) -> None:
        self._db = db

    async def handle(self, org_id: str, entity_id: str) -> list[dict]:
        async with self._db.session() as session:
            rows = (
                await session.execute(
                    select(JournalEntryReadModel)
                    .where(JournalEntryReadModel.org_id == org_id, JournalEntryReadModel.entity_id == entity_id)
                    .options(selectinload(JournalEntryReadModel.lines))
                    .order_by(JournalEntryReadModel.entry_date.desc(), JournalEntryReadModel.created_at.desc())
                )
            ).scalars().all()
            return [
                {
                    'id': row.id,
                    'entryDate': row.entry_date.isoformat(),
                    'description': row.description,
                    'status': row.status,
                    'reference': row.reference,
                    'createdBy': row.created_by,
                    'entityId': row.entity_id,
                    'createdAt': row.created_at.isoformat(),
                    'lines': [
                        {
                            'accountCode': line.account_code,
                            'accountName': line.account_name,
                            'debit': {'amount': f'{Decimal(str(line.debit or 0)):.2f}', 'currency': row.currency},
                            'credit': {'amount': f'{Decimal(str(line.credit or 0)):.2f}', 'currency': row.currency},
                            'description': line.description or '',
                        }
                        for line in row.lines
                    ],
                }
                for row in rows
            ]


class GetTrialBalanceQueryHandler:
    def __init__(self, db) -> None:
        self._db = db

    async def handle(self, org_id: str, entity_id: str) -> list[dict]:
        async with self._db.session() as session:
            rows = (await session.execute(select(AccountReadModel).where(AccountReadModel.org_id == org_id, AccountReadModel.entity_id == entity_id).order_by(AccountReadModel.code.asc()))).scalars().all()
            return [
                {
                    'accountCode': row.code,
                    'accountName': row.name,
                    'accountType': row.type,
                    'debit': {'amount': f'{max(Decimal(str(row.balance or 0)), Decimal("0")):.2f}', 'currency': row.currency},
                    'credit': {'amount': f'{max(-Decimal(str(row.balance or 0)), Decimal("0")):.2f}', 'currency': row.currency},
                }
                for row in rows
            ]
