from __future__ import annotations

from decimal import Decimal

from fastapi import APIRouter, Depends, HTTPException, Query
from pydantic import BaseModel, Field

from api.dependencies import ensure_entity_access, get_container, require_role
from application.common import ActorMetadata, Role
from application.services.payroll_service import PayrollService

router = APIRouter(prefix='/payroll', tags=['payroll'])


class CreatePayrollRunRequest(BaseModel):
    entity_id: str
    period: str
    employee_count: int = Field(gt=0)
    gross_total: Decimal = Field(gt=0)
    tax_withheld: Decimal = Field(ge=0)
    currency: str = 'USD'


@router.get('/runs')
async def list_runs(entity_id: str = Query(...), actor: ActorMetadata = Depends(require_role(Role.ORG_ADMIN, Role.ENTITY_CONTROLLER, Role.TEAM_ACCOUNTANT, Role.TEAM_VIEWER)), container=Depends(get_container)):
    ensure_entity_access(entity_id, actor)
    return await PayrollService(container.db).list_runs(actor.org_id, entity_id)


@router.post('/runs')
async def create_run(payload: CreatePayrollRunRequest, actor: ActorMetadata = Depends(require_role(Role.ORG_ADMIN, Role.ENTITY_CONTROLLER, Role.TEAM_ACCOUNTANT)), container=Depends(get_container)):
    ensure_entity_access(payload.entity_id, actor)
    try:
        return await PayrollService(container.db).create_run(org_id=actor.org_id, **payload.model_dump())
    except ValueError as exc:
        raise HTTPException(status_code=400, detail=str(exc)) from exc


@router.post('/runs/{run_id}/process')
async def process_run(run_id: str, actor: ActorMetadata = Depends(require_role(Role.ORG_ADMIN, Role.ENTITY_CONTROLLER, Role.TEAM_ACCOUNTANT)), container=Depends(get_container)):
    try:
        return await PayrollService(container.db).transition(actor.org_id, run_id, 'process')
    except ValueError as exc:
        raise HTTPException(status_code=400, detail=str(exc)) from exc


@router.post('/runs/{run_id}/approve')
async def approve_run(run_id: str, actor: ActorMetadata = Depends(require_role(Role.ORG_ADMIN, Role.ENTITY_CONTROLLER, Role.TEAM_ACCOUNTANT)), container=Depends(get_container)):
    try:
        return await PayrollService(container.db).transition(actor.org_id, run_id, 'approve')
    except ValueError as exc:
        raise HTTPException(status_code=400, detail=str(exc)) from exc


@router.post('/runs/{run_id}/pay')
async def pay_run(run_id: str, actor: ActorMetadata = Depends(require_role(Role.ORG_ADMIN, Role.ENTITY_CONTROLLER, Role.TEAM_ACCOUNTANT)), container=Depends(get_container)):
    try:
        return await PayrollService(container.db).transition(actor.org_id, run_id, 'pay')
    except ValueError as exc:
        raise HTTPException(status_code=400, detail=str(exc)) from exc
