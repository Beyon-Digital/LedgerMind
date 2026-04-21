from __future__ import annotations

from fastapi import APIRouter, Depends, HTTPException
from pydantic import BaseModel

from api.dependencies import get_container, get_current_actor, require_role
from application.common import ActorMetadata, Role
from application.services.organisation_service import OrganisationService

router = APIRouter(prefix='/orgs', tags=['organisations'])


class CreateOrgRequest(BaseModel):
    name: str
    country_code: str = 'US'
    legal_type: str | None = None
    industry: str | None = None
    timezone: str = 'UTC'


class UpdateOrgRequest(BaseModel):
    name: str | None = None
    country_code: str | None = None
    legal_type: str | None = None
    industry: str | None = None
    timezone: str | None = None
    address_line1: str | None = None
    address_line2: str | None = None
    address_city: str | None = None
    address_state: str | None = None
    address_postcode: str | None = None
    logo_url: str | None = None


class CreateEntityRequest(BaseModel):
    name: str
    jurisdiction: str
    base_currency: str
    legal_form: str | None = None
    industry: str | None = None
    fiscal_year_start: str | None = None


class UpdateEntityRequest(BaseModel):
    name: str | None = None
    jurisdiction: str | None = None
    base_currency: str | None = None
    legal_form: str | None = None
    industry: str | None = None
    address_line1: str | None = None
    address_city: str | None = None
    address_country: str | None = None
    tax_registration_number: str | None = None
    fiscal_year_start: str | None = None
    financial_year_end: str | None = None


@router.get('/')
async def list_orgs(actor: ActorMetadata = Depends(get_current_actor), container=Depends(get_container)):
    service = OrganisationService(container.db)
    return await service.list_orgs(actor.user_id)


@router.post('/')
async def create_org(payload: CreateOrgRequest, actor: ActorMetadata = Depends(get_current_actor), container=Depends(get_container)):
    service = OrganisationService(container.db)
    return await service.create_org(user_id=actor.user_id, **payload.model_dump())


@router.get('/{org_id}')
async def get_org(org_id: str, actor: ActorMetadata = Depends(get_current_actor), container=Depends(get_container)):
    service = OrganisationService(container.db)
    try:
        return await service.get_org(org_id, actor.user_id)
    except ValueError as exc:
        raise HTTPException(status_code=404, detail=str(exc)) from exc


@router.put('/{org_id}')
async def update_org(org_id: str, payload: UpdateOrgRequest, actor: ActorMetadata = Depends(require_role(Role.ORG_ADMIN)), container=Depends(get_container)):
    service = OrganisationService(container.db)
    data = {k: v for k, v in payload.model_dump().items() if v is not None}
    try:
        return await service.update_org(org_id, data=data)
    except ValueError as exc:
        raise HTTPException(status_code=404, detail=str(exc)) from exc


@router.post('/{org_id}/switch')
async def switch_org(org_id: str, actor: ActorMetadata = Depends(get_current_actor), container=Depends(get_container)):
    service = OrganisationService(container.db)
    try:
        return await service.switch_org(actor.user_id, org_id)
    except ValueError as exc:
        raise HTTPException(status_code=403, detail=str(exc)) from exc


@router.get('/{org_id}/entities')
async def list_entities(org_id: str, actor: ActorMetadata = Depends(get_current_actor), container=Depends(get_container)):
    service = OrganisationService(container.db)
    return await service.list_entities(org_id)


@router.post('/{org_id}/entities')
async def create_entity(org_id: str, payload: CreateEntityRequest, actor: ActorMetadata = Depends(require_role(Role.ORG_ADMIN, Role.ENTITY_CONTROLLER)), container=Depends(get_container)):
    service = OrganisationService(container.db)
    return await service.create_entity(org_id, **payload.model_dump())


@router.put('/{org_id}/entities/{entity_id}')
async def update_entity(org_id: str, entity_id: str, payload: UpdateEntityRequest, actor: ActorMetadata = Depends(require_role(Role.ORG_ADMIN, Role.ENTITY_CONTROLLER)), container=Depends(get_container)):
    service = OrganisationService(container.db)
    data = {k: v for k, v in payload.model_dump().items() if v is not None}
    try:
        return await service.update_entity(entity_id, data=data)
    except ValueError as exc:
        raise HTTPException(status_code=404, detail=str(exc)) from exc


@router.delete('/{org_id}/entities/{entity_id}')
async def delete_entity(org_id: str, entity_id: str, actor: ActorMetadata = Depends(require_role(Role.ORG_ADMIN)), container=Depends(get_container)):
    service = OrganisationService(container.db)
    try:
        await service.delete_entity(entity_id)
        return {'status': 'deleted'}
    except ValueError as exc:
        raise HTTPException(status_code=404, detail=str(exc)) from exc
