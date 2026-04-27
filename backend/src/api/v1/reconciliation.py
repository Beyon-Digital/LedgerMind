from __future__ import annotations

from fastapi import APIRouter, Depends, HTTPException, Query
from pydantic import BaseModel

from api.dependencies import ensure_entity_access, get_container, require_role
from application.common import ActorMetadata, Role
from application.services.reconciliation_service import ReconciliationService

router = APIRouter(prefix='/reconciliation', tags=['reconciliation'])


class ConnectBankRequest(BaseModel):
    entity_id: str
    provider: str = 'plaid-sandbox'


class MatchTransactionRequest(BaseModel):
    journal_entry_id: str
    category: str | None = None


@router.get('/connections')
async def list_connections(entity_id: str = Query(...), actor: ActorMetadata = Depends(require_role(Role.ORG_ADMIN, Role.ENTITY_CONTROLLER, Role.TEAM_ACCOUNTANT, Role.TEAM_VIEWER)), container=Depends(get_container)):
    ensure_entity_access(entity_id, actor)
    return await ReconciliationService(container.db).list_connections(actor.org_id, entity_id)


@router.post('/connections')
async def connect_bank(payload: ConnectBankRequest, actor: ActorMetadata = Depends(require_role(Role.ORG_ADMIN, Role.ENTITY_CONTROLLER, Role.TEAM_ACCOUNTANT)), container=Depends(get_container)):
    ensure_entity_access(payload.entity_id, actor)
    return await ReconciliationService(container.db).connect_bank(actor.org_id, payload.entity_id, payload.provider)


@router.get('/transactions')
async def list_transactions(entity_id: str = Query(...), actor: ActorMetadata = Depends(require_role(Role.ORG_ADMIN, Role.ENTITY_CONTROLLER, Role.TEAM_ACCOUNTANT, Role.TEAM_VIEWER)), container=Depends(get_container)):
    ensure_entity_access(entity_id, actor)
    return await ReconciliationService(container.db).list_transactions(actor.org_id, entity_id)


@router.post('/transactions/{transaction_id}/match')
async def match_transaction(transaction_id: str, payload: MatchTransactionRequest, actor: ActorMetadata = Depends(require_role(Role.ORG_ADMIN, Role.ENTITY_CONTROLLER, Role.TEAM_ACCOUNTANT)), container=Depends(get_container)):
    try:
        return await ReconciliationService(container.db).match_transaction(actor.org_id, transaction_id, payload.journal_entry_id, payload.category)
    except ValueError as exc:
        raise HTTPException(status_code=400, detail=str(exc)) from exc


@router.post('/transactions/{transaction_id}/reconcile')
async def reconcile_transaction(transaction_id: str, actor: ActorMetadata = Depends(require_role(Role.ORG_ADMIN, Role.ENTITY_CONTROLLER, Role.TEAM_ACCOUNTANT)), container=Depends(get_container)):
    try:
        return await ReconciliationService(container.db).reconcile_transaction(actor.org_id, transaction_id)
    except ValueError as exc:
        raise HTTPException(status_code=400, detail=str(exc)) from exc


@router.get('/status')
async def summary(entity_id: str = Query(...), actor: ActorMetadata = Depends(require_role(Role.ORG_ADMIN, Role.ENTITY_CONTROLLER, Role.TEAM_ACCOUNTANT, Role.TEAM_VIEWER)), container=Depends(get_container)):
    ensure_entity_access(entity_id, actor)
    return await ReconciliationService(container.db).summary(actor.org_id, entity_id)
