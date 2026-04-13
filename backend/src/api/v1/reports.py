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
    return await GetFinancialReportQueryHandler(container.db).handle({'entity_id': entity_id, 'report_type': 'income-statement', 'generated_at': datetime.now(UTC).isoformat()})


@router.get('/balance-sheet')
async def balance_sheet(entity_id: str = Query(...), actor: ActorMetadata = Depends(require_role(Role.ORG_ADMIN, Role.ENTITY_CONTROLLER, Role.TEAM_ACCOUNTANT, Role.TEAM_VIEWER)), container=Depends(get_container)):
    ensure_entity_access(entity_id, actor)
    return await GetFinancialReportQueryHandler(container.db).handle({'entity_id': entity_id, 'report_type': 'balance-sheet', 'generated_at': datetime.now(UTC).isoformat()})


@router.get('/cash-flow')
async def cash_flow(entity_id: str = Query(...), actor: ActorMetadata = Depends(require_role(Role.ORG_ADMIN, Role.ENTITY_CONTROLLER, Role.TEAM_ACCOUNTANT, Role.TEAM_VIEWER)), container=Depends(get_container)):
    ensure_entity_access(entity_id, actor)
    return await GetFinancialReportQueryHandler(container.db).handle({'entity_id': entity_id, 'report_type': 'cash-flow', 'generated_at': datetime.now(UTC).isoformat()})


@router.get('/trial-balance')
async def trial_balance_passthrough(entity_id: str = Query(...), actor: ActorMetadata = Depends(require_role(Role.ORG_ADMIN, Role.ENTITY_CONTROLLER, Role.TEAM_ACCOUNTANT, Role.TEAM_VIEWER)), container=Depends(get_container)):
    ensure_entity_access(entity_id, actor)
    from application.queries.ledger_queries import GetTrialBalanceQueryHandler
    return await GetTrialBalanceQueryHandler(container.db).handle(entity_id)
