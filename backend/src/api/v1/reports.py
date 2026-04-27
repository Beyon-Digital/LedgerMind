from __future__ import annotations

from datetime import UTC, datetime

from fastapi import APIRouter, Depends, Query

from api.dependencies import ensure_entity_access, get_container, require_role
from application.common import ActorMetadata, Role
from application.queries.report_queries import GetFinancialReportQueryHandler

router = APIRouter(prefix='/reports', tags=['reports'])


@router.get('/income-statement')
async def income_statement(entity_id: str = Query(...), actor: ActorMetadata = Depends(require_role(Role.ORG_ADMIN, Role.ENTITY_CONTROLLER, Role.TEAM_ACCOUNTANT, Role.TEAM_VIEWER)), container=Depends(get_container)):
    ensure_entity_access(entity_id, actor)
    return await GetFinancialReportQueryHandler(container.db).handle({'org_id': actor.org_id, 'entity_id': entity_id, 'report_type': 'income-statement', 'generated_at': datetime.now(UTC).isoformat()})


@router.get('/balance-sheet')
async def balance_sheet(entity_id: str = Query(...), actor: ActorMetadata = Depends(require_role(Role.ORG_ADMIN, Role.ENTITY_CONTROLLER, Role.TEAM_ACCOUNTANT, Role.TEAM_VIEWER)), container=Depends(get_container)):
    ensure_entity_access(entity_id, actor)
    return await GetFinancialReportQueryHandler(container.db).handle({'org_id': actor.org_id, 'entity_id': entity_id, 'report_type': 'balance-sheet', 'generated_at': datetime.now(UTC).isoformat()})


@router.get('/cash-flow')
async def cash_flow(entity_id: str = Query(...), actor: ActorMetadata = Depends(require_role(Role.ORG_ADMIN, Role.ENTITY_CONTROLLER, Role.TEAM_ACCOUNTANT, Role.TEAM_VIEWER)), container=Depends(get_container)):
    ensure_entity_access(entity_id, actor)
    return await GetFinancialReportQueryHandler(container.db).handle({'org_id': actor.org_id, 'entity_id': entity_id, 'report_type': 'cash-flow', 'generated_at': datetime.now(UTC).isoformat()})


@router.get('/trial-balance')
async def trial_balance_passthrough(entity_id: str = Query(...), actor: ActorMetadata = Depends(require_role(Role.ORG_ADMIN, Role.ENTITY_CONTROLLER, Role.TEAM_ACCOUNTANT, Role.TEAM_VIEWER)), container=Depends(get_container)):
    ensure_entity_access(entity_id, actor)
    from application.queries.ledger_queries import GetTrialBalanceQueryHandler
    return await GetTrialBalanceQueryHandler(container.db).handle(actor.org_id, entity_id)


@router.get('/health-summary')
async def health_summary(
    entity_id: str,
    actor: ActorMetadata = Depends(require_role(Role.ORG_ADMIN, Role.ENTITY_CONTROLLER, Role.TEAM_ACCOUNTANT, Role.TEAM_VIEWER)),
    container=Depends(get_container),
):
    """Return key financial health indicators for the dashboard."""
    ensure_entity_access(entity_id, actor)
    import datetime as dt
    from sqlalchemy import func, select

    from infrastructure.database.models.invoice_models import InvoiceModel
    from infrastructure.database.models.tax_models import TaxFilingModel

    now = datetime.now(UTC)
    thirty_days_ago = now - dt.timedelta(days=30)

    async with container.db.session() as session:
        try:
            overdue_result = await session.execute(
                select(func.count(InvoiceModel.id)).where(
                    InvoiceModel.org_id == actor.org_id,
                    InvoiceModel.entity_id == entity_id,
                    InvoiceModel.status == 'OVERDUE',
                )
            )
            overdue_count = overdue_result.scalar_one_or_none() or 0
        except Exception:
            overdue_count = 0

        next_deadline_days = None
        next_jurisdiction = None
        try:
            deadline_result = await session.execute(
                select(TaxFilingModel).where(
                    TaxFilingModel.org_id == actor.org_id,
                    TaxFilingModel.entity_id == entity_id,
                    TaxFilingModel.status.in_(['draft', 'pending_approval']),
                ).order_by(TaxFilingModel.period_end)
            )
            next_filing = deadline_result.scalar_one_or_none()
            if next_filing and next_filing.period_end:
                try:
                    period_end = dt.datetime.fromisoformat(str(next_filing.period_end))
                    if period_end.tzinfo is None:
                        period_end = period_end.replace(tzinfo=dt.timezone.utc)
                    next_deadline_days = max(0, (period_end - now).days)
                    next_jurisdiction = next_filing.jurisdiction
                except Exception:
                    pass
        except Exception:
            pass

    return {
        'cash_runway_days': None,
        'overdue_invoice_count': overdue_count,
        'overdue_invoice_total': {},
        'next_tax_deadline_days': next_deadline_days,
        'next_tax_jurisdiction': next_jurisdiction,
        'reconciliation_lag_days': None,
    }
