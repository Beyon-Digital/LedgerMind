from __future__ import annotations

from datetime import UTC, datetime
from decimal import Decimal
from uuid import uuid4

from sqlalchemy import select

from domain.payroll.aggregates import PayrollRunAggregate
from infrastructure.database.models.payroll_models import PayrollRunModel


class PayrollService:
    def __init__(self, db) -> None:
        self._db = db

    async def list_runs(self, org_id: str, entity_id: str) -> list[dict]:
        async with self._db.session() as session:
            rows = (await session.execute(select(PayrollRunModel).where(PayrollRunModel.org_id == org_id, PayrollRunModel.entity_id == entity_id).order_by(PayrollRunModel.created_at.desc()))).scalars().all()
            return [self._serialize(row) for row in rows]

    async def create_run(self, *, org_id: str, entity_id: str, period: str, employee_count: int, gross_total: Decimal, tax_withheld: Decimal, currency: str = 'USD') -> dict:
        if employee_count <= 0:
            raise ValueError('Employee count must be positive')
        if gross_total <= 0:
            raise ValueError('Gross total must be positive')
        if tax_withheld < 0:
            raise ValueError('Tax withheld cannot be negative')
        run = PayrollRunModel(
            id=str(uuid4()),
            org_id=org_id,
            entity_id=entity_id,
            period=period,
            employee_count=employee_count,
            gross_total=gross_total.quantize(Decimal('0.01')),
            tax_withheld=tax_withheld.quantize(Decimal('0.01')),
            net_pay=(gross_total - tax_withheld).quantize(Decimal('0.01')),
            currency=currency,
            status='PENDING',
        )
        async with self._db.session() as session:
            session.add(run)
            await session.commit()
            await session.refresh(run)
            return self._serialize(run)

    async def transition(self, org_id: str, run_id: str, action: str) -> dict:
        async with self._db.session() as session:
            run = (await session.execute(select(PayrollRunModel).where(PayrollRunModel.id == run_id, PayrollRunModel.org_id == org_id))).scalar_one_or_none()
            if run is None:
                raise ValueError('Payroll run not found')
            aggregate = PayrollRunAggregate(status=run.status)
            if action == 'process':
                aggregate.process()
            elif action == 'approve':
                aggregate.approve()
            elif action == 'pay':
                aggregate.pay()
            else:
                raise ValueError('Unsupported payroll action')
            run.status = aggregate.status
            run.updated_at = datetime.now(UTC)
            await session.commit()
            await session.refresh(run)
            return self._serialize(run)

    def _serialize(self, run: PayrollRunModel) -> dict:
        return {
            'id': run.id,
            'period': run.period,
            'employeeCount': run.employee_count,
            'grossTotal': {'amount': f'{Decimal(str(run.gross_total or 0)):.2f}', 'currency': run.currency},
            'taxWithheld': {'amount': f'{Decimal(str(run.tax_withheld or 0)):.2f}', 'currency': run.currency},
            'netPay': {'amount': f'{Decimal(str(run.net_pay or 0)):.2f}', 'currency': run.currency},
            'status': run.status,
            'entityId': run.entity_id,
        }
