from __future__ import annotations

from fastapi import APIRouter, Depends, HTTPException, Query
from pydantic import BaseModel

from api.dependencies import ensure_entity_access, get_container, require_feature, require_role
from application.common import ActorMetadata, Role
from application.services.tax_filing_service import TaxFilingService

router = APIRouter(prefix='/tax', tags=['tax-filing'])


class PrepareFilingRequest(BaseModel):
    entity_id: str
    period_start: str
    period_end: str
    jurisdiction: str


@router.post('/filings/prepare')
async def prepare_filing(
    payload: PrepareFilingRequest,
    actor: ActorMetadata = Depends(require_feature('tax_filing')),
    container=Depends(get_container),
):
    ensure_entity_access(payload.entity_id, actor)
    return await TaxFilingService(container.db, container.llm).prepare_filing(
        entity_id=payload.entity_id,
        org_id=actor.org_id,
        period_start=payload.period_start,
        period_end=payload.period_end,
        jurisdiction=payload.jurisdiction,
    )


@router.post('/filings/{filing_id}/approve')
async def approve_filing(
    filing_id: str,
    actor: ActorMetadata = Depends(require_role(Role.ORG_ADMIN, Role.ENTITY_CONTROLLER)),
    container=Depends(get_container),
):
    try:
        return await TaxFilingService(container.db, container.llm).approve_filing(
            org_id=actor.org_id, filing_id=filing_id, approver_id=actor.user_id
        )
    except ValueError as exc:
        raise HTTPException(status_code=400, detail=str(exc)) from exc


@router.post('/filings/{filing_id}/submit')
async def submit_filing(
    filing_id: str,
    actor: ActorMetadata = Depends(require_feature('tax_filing')),
    container=Depends(get_container),
):
    if not actor.has_any_role(Role.ORG_ADMIN):
        raise HTTPException(status_code=403, detail='Only org admins can submit filings')
    try:
        from infrastructure.tax.base_tax_adapter import BaseTaxAdapter
        return await TaxFilingService(container.db, container.llm).submit_filing(
            org_id=actor.org_id,
            filing_id=filing_id,
            approver_id=actor.user_id,
            tax_port=BaseTaxAdapter(),
        )
    except ValueError as exc:
        raise HTTPException(status_code=400, detail=str(exc)) from exc


@router.get('/filings')
async def list_filings(
    entity_id: str = Query(...),
    actor: ActorMetadata = Depends(require_role(Role.ORG_ADMIN, Role.ENTITY_CONTROLLER, Role.TEAM_ACCOUNTANT, Role.TEAM_VIEWER)),
    container=Depends(get_container),
):
    ensure_entity_access(entity_id, actor)
    return await TaxFilingService(container.db, container.llm).list_filings(actor.org_id, entity_id)


@router.get('/filings/{filing_id}')
async def get_filing(
    filing_id: str,
    actor: ActorMetadata = Depends(require_role(Role.ORG_ADMIN, Role.ENTITY_CONTROLLER, Role.TEAM_ACCOUNTANT, Role.TEAM_VIEWER)),
    container=Depends(get_container),
):
    try:
        return await TaxFilingService(container.db, container.llm).get_filing(actor.org_id, filing_id)
    except ValueError as exc:
        raise HTTPException(status_code=404, detail=str(exc)) from exc


@router.get('/deadlines')
async def get_tax_deadlines(
    entity_id: str,
    actor: ActorMetadata = Depends(require_role(Role.ORG_ADMIN, Role.ENTITY_CONTROLLER, Role.TEAM_ACCOUNTANT, Role.TEAM_VIEWER)),
    container=Depends(get_container),
):
    """Return upcoming tax deadlines for an entity."""
    ensure_entity_access(entity_id, actor)
    from sqlalchemy import select

    from infrastructure.database.models.tax_models import TaxFilingModel
    async with container.db.session() as session:
        result = await session.execute(
            select(TaxFilingModel).where(
                TaxFilingModel.org_id == actor.org_id,
                TaxFilingModel.entity_id == entity_id,
                TaxFilingModel.status.in_(['draft', 'pending_approval', 'submitted']),
            ).order_by(TaxFilingModel.period_end)
        )
        filings = result.scalars().all()
        return [
            {
                'id': f.id,
                'name': f'Tax Filing {f.period_start} - {f.period_end}',
                'dueDate': f.period_end,
                'jurisdiction': f.jurisdiction,
                'status': f.status,
            }
            for f in filings
        ]
