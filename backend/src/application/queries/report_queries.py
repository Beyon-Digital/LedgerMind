from __future__ import annotations

from decimal import Decimal

from sqlalchemy import select
from sqlalchemy.orm import selectinload

from infrastructure.database.models.ledger_models import JournalEntryReadModel


class GetFinancialReportQueryHandler:
    def __init__(self, db) -> None:
        self._db = db

    async def handle(self, query: dict) -> dict:
        org_id = query['org_id']
        entity_id = query['entity_id']
        report_type = query['report_type']
        async with self._db.session() as session:
            rows = (
                await session.execute(
                    select(JournalEntryReadModel)
                    .where(JournalEntryReadModel.org_id == org_id, JournalEntryReadModel.entity_id == entity_id)
                    .options(selectinload(JournalEntryReadModel.lines))
                )
            ).scalars().all()
        revenue = Decimal('0')
        expense = Decimal('0')
        assets = Decimal('0')
        liabilities = Decimal('0')
        for row in rows:
            for line in row.lines:
                code = line.account_code[:1]
                debit = Decimal(str(line.debit or 0))
                credit = Decimal(str(line.credit or 0))
                net = debit - credit
                if code == '1':
                    assets += net
                elif code == '2':
                    liabilities += credit - debit
                elif code == '4':
                    revenue += credit - debit
                elif code == '5':
                    expense += debit - credit
        if report_type == 'income-statement':
            return {
                'title': 'Income Statement',
                'periodStart': query.get('period_start') or '',
                'periodEnd': query.get('period_end') or '',
                'generatedAt': query.get('generated_at'),
                'sections': [
                    {'title': 'Revenue', 'rows': [{'label': 'Revenue', 'amount': {'amount': f'{revenue:.2f}', 'currency': 'USD'}}], 'total': {'amount': f'{revenue:.2f}', 'currency': 'USD'}},
                    {'title': 'Expenses', 'rows': [{'label': 'Expenses', 'amount': {'amount': f'{expense:.2f}', 'currency': 'USD'}}], 'total': {'amount': f'{expense:.2f}', 'currency': 'USD'}},
                ],
            }
        if report_type == 'balance-sheet':
            return {
                'title': 'Balance Sheet',
                'periodStart': query.get('period_start') or '',
                'periodEnd': query.get('period_end') or '',
                'generatedAt': query.get('generated_at'),
                'sections': [
                    {'title': 'Assets', 'rows': [{'label': 'Assets', 'amount': {'amount': f'{assets:.2f}', 'currency': 'USD'}}], 'total': {'amount': f'{assets:.2f}', 'currency': 'USD'}},
                    {'title': 'Liabilities', 'rows': [{'label': 'Liabilities', 'amount': {'amount': f'{liabilities:.2f}', 'currency': 'USD'}}], 'total': {'amount': f'{liabilities:.2f}', 'currency': 'USD'}},
                ],
            }
        return {
            'title': 'Cash Flow',
            'periodStart': query.get('period_start') or '',
            'periodEnd': query.get('period_end') or '',
            'generatedAt': query.get('generated_at'),
            'sections': [
                {'title': 'Operating Activities', 'rows': [{'label': 'Net Income', 'amount': {'amount': f'{(revenue-expense):.2f}', 'currency': 'USD'}}], 'total': {'amount': f'{(revenue-expense):.2f}', 'currency': 'USD'}},
            ],
        }
