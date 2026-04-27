from __future__ import annotations

from decimal import Decimal

from fastapi import APIRouter, Depends, HTTPException, Query
from pydantic import BaseModel, Field

from api.dependencies import ensure_entity_access, get_container, require_role
from application.common import ActorMetadata, Role
from application.services.inventory_service import InventoryService

router = APIRouter(prefix='/inventory', tags=['inventory'])


class ReceiveInventoryRequest(BaseModel):
    entity_id: str
    sku: str
    name: str
    quantity: int = Field(gt=0)
    unit_cost: Decimal = Field(gt=0)
    currency: str = 'USD'


class IssueInventoryRequest(BaseModel):
    quantity: int = Field(gt=0)


@router.get('/items')
async def list_items(entity_id: str = Query(...), actor: ActorMetadata = Depends(require_role(Role.ORG_ADMIN, Role.ENTITY_CONTROLLER, Role.TEAM_ACCOUNTANT, Role.TEAM_VIEWER)), container=Depends(get_container)):
    ensure_entity_access(entity_id, actor)
    return await InventoryService(container.db).list_items(actor.org_id, entity_id)


@router.post('/items')
async def receive_item(payload: ReceiveInventoryRequest, actor: ActorMetadata = Depends(require_role(Role.ORG_ADMIN, Role.ENTITY_CONTROLLER, Role.TEAM_ACCOUNTANT)), container=Depends(get_container)):
    ensure_entity_access(payload.entity_id, actor)
    try:
        return await InventoryService(container.db).receive(org_id=actor.org_id, **payload.model_dump())
    except ValueError as exc:
        raise HTTPException(status_code=400, detail=str(exc)) from exc


@router.post('/items/{item_id}/issue')
async def issue_item(item_id: str, payload: IssueInventoryRequest, actor: ActorMetadata = Depends(require_role(Role.ORG_ADMIN, Role.ENTITY_CONTROLLER, Role.TEAM_ACCOUNTANT)), container=Depends(get_container)):
    try:
        return await InventoryService(container.db).issue(actor.org_id, item_id, payload.quantity)
    except ValueError as exc:
        raise HTTPException(status_code=400, detail=str(exc)) from exc
