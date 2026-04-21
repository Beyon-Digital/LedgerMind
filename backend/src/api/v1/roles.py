from __future__ import annotations

from fastapi import APIRouter, Depends, HTTPException
from pydantic import BaseModel

from api.dependencies import get_container, require_role
from application.common import ActorMetadata, Role
from application.services.rbac_service import RbacService

router = APIRouter(prefix='/orgs/{org_id}/roles', tags=['roles'])


class CreateRoleRequest(BaseModel):
    name: str
    description: str = ''
    permission_ids: list[str]


class UpdateRoleRequest(BaseModel):
    name: str | None = None
    description: str | None = None
    permission_ids: list[str] | None = None


@router.get('/permissions')
async def list_permissions(org_id: str, actor: ActorMetadata = Depends(require_role(Role.ORG_ADMIN)), container=Depends(get_container)):
    service = RbacService(container.db)
    return await service.list_permissions()


@router.get('/')
async def list_roles(org_id: str, actor: ActorMetadata = Depends(require_role(Role.ORG_ADMIN)), container=Depends(get_container)):
    service = RbacService(container.db)
    return await service.list_role_presets(org_id)


@router.post('/')
async def create_role(org_id: str, payload: CreateRoleRequest, actor: ActorMetadata = Depends(require_role(Role.ORG_ADMIN)), container=Depends(get_container)):
    service = RbacService(container.db)
    return await service.create_role_preset(org_id, **payload.model_dump())


@router.put('/{role_id}')
async def update_role(org_id: str, role_id: str, payload: UpdateRoleRequest, actor: ActorMetadata = Depends(require_role(Role.ORG_ADMIN)), container=Depends(get_container)):
    service = RbacService(container.db)
    data = {k: v for k, v in payload.model_dump().items() if v is not None}
    try:
        return await service.update_role_preset(role_id, org_id, **data)
    except ValueError as exc:
        raise HTTPException(status_code=400, detail=str(exc)) from exc


@router.delete('/{role_id}')
async def delete_role(org_id: str, role_id: str, actor: ActorMetadata = Depends(require_role(Role.ORG_ADMIN)), container=Depends(get_container)):
    service = RbacService(container.db)
    try:
        await service.delete_role_preset(role_id, org_id)
        return {'status': 'deleted'}
    except ValueError as exc:
        raise HTTPException(status_code=400, detail=str(exc)) from exc


@router.get('/members')
async def list_members(org_id: str, actor: ActorMetadata = Depends(require_role(Role.ORG_ADMIN)), container=Depends(get_container)):
    service = RbacService(container.db)
    return await service.list_members(org_id)
