from __future__ import annotations

from pydantic import BaseModel, Field
from fastapi import APIRouter, Depends, HTTPException

from api.dependencies import get_container, require_role, get_current_actor
from application.common import ActorMetadata, Role
from application.services.auth_service import AuthService

router = APIRouter(prefix='/auth', tags=['auth'])


class RegisterRequest(BaseModel):
    organisation_name: str = Field(min_length=2)
    entity_name: str = Field(min_length=2)
    full_name: str = Field(min_length=2)
    email: str
    password: str = Field(min_length=8)
    country_code: str = 'US'
    base_currency: str = 'USD'


class LoginRequest(BaseModel):
    email: str
    password: str


class RefreshRequest(BaseModel):
    refresh_token: str


class InviteRequest(BaseModel):
    full_name: str
    email: str
    password: str = Field(min_length=8)
    roles: list[str] = Field(default_factory=lambda: [Role.TEAM_VIEWER])


@router.post('/register')
async def register(payload: RegisterRequest, container=Depends(get_container)):
    service = AuthService(container.db)
    try:
        return await service.register(**payload.model_dump())
    except ValueError as exc:
        raise HTTPException(status_code=400, detail=str(exc)) from exc


@router.post('/login')
async def login(payload: LoginRequest, container=Depends(get_container)):
    service = AuthService(container.db)
    try:
        return await service.login(**payload.model_dump())
    except ValueError as exc:
        raise HTTPException(status_code=401, detail=str(exc)) from exc


@router.post('/refresh')
async def refresh(payload: RefreshRequest, container=Depends(get_container)):
    service = AuthService(container.db)
    try:
        return await service.refresh(payload.refresh_token)
    except ValueError as exc:
        raise HTTPException(status_code=401, detail=str(exc)) from exc


@router.post('/invite')
async def invite(payload: InviteRequest, actor: ActorMetadata = Depends(require_role(Role.ORG_ADMIN)), container=Depends(get_container)):
    service = AuthService(container.db)
    return await service.invite(actor=actor, **payload.model_dump())


@router.get('/me')
async def me(actor: ActorMetadata = Depends(get_current_actor)):
    return {'user_id': actor.user_id, 'org_id': actor.org_id, 'entity_ids': actor.entity_ids, 'roles': actor.roles, 'email': actor.email}
