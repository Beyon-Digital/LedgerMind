from __future__ import annotations

from fastapi import APIRouter, Depends, HTTPException, Query
from pydantic import BaseModel, Field

from api.dependencies import ensure_entity_access, get_container, require_feature, require_role
from application.common import ActorMetadata, Role
from application.services.ai_copilot_service import AICopilotService

router = APIRouter(prefix='/copilot', tags=['copilot'])


class CopilotChatRequest(BaseModel):
    entity_id: str
    message: str = Field(min_length=2)


@router.get('/messages')
async def list_messages(
    entity_id: str = Query(...),
    actor: ActorMetadata = Depends(require_role(Role.ORG_ADMIN, Role.ENTITY_CONTROLLER, Role.TEAM_ACCOUNTANT, Role.TEAM_VIEWER)),
    container=Depends(get_container),
):
    ensure_entity_access(entity_id, actor)
    return await AICopilotService(container.db, container.llm, org_id=actor.org_id, user_id=actor.user_id).list_messages(entity_id)


@router.post('/chat')
async def chat(
    payload: CopilotChatRequest,
    actor: ActorMetadata = Depends(require_feature('copilot_chat')),
    container=Depends(get_container),
):
    ensure_entity_access(payload.entity_id, actor)
    return await AICopilotService(container.db, container.llm, org_id=actor.org_id, user_id=actor.user_id).chat(
        entity_id=payload.entity_id, message=payload.message
    )


@router.get('/suggestions')
async def list_suggestions(
    entity_id: str = Query(...),
    actor: ActorMetadata = Depends(require_role(Role.ORG_ADMIN, Role.ENTITY_CONTROLLER, Role.TEAM_ACCOUNTANT, Role.TEAM_VIEWER)),
    container=Depends(get_container),
):
    ensure_entity_access(entity_id, actor)
    return await AICopilotService(container.db, container.llm, org_id=actor.org_id, user_id=actor.user_id).list_suggestions(entity_id)


@router.post('/suggestions/{suggestion_id}/approve')
async def approve_suggestion(
    suggestion_id: str,
    actor: ActorMetadata = Depends(require_role(Role.ORG_ADMIN, Role.ENTITY_CONTROLLER, Role.TEAM_ACCOUNTANT)),
    container=Depends(get_container),
):
    try:
        return await AICopilotService(container.db, container.llm, org_id=actor.org_id, user_id=actor.user_id).set_suggestion_status(suggestion_id, 'approved')
    except ValueError as exc:
        raise HTTPException(status_code=404, detail=str(exc)) from exc


@router.post('/suggestions/{suggestion_id}/reject')
async def reject_suggestion(
    suggestion_id: str,
    actor: ActorMetadata = Depends(require_role(Role.ORG_ADMIN, Role.ENTITY_CONTROLLER, Role.TEAM_ACCOUNTANT)),
    container=Depends(get_container),
):
    try:
        return await AICopilotService(container.db, container.llm, org_id=actor.org_id, user_id=actor.user_id).set_suggestion_status(suggestion_id, 'rejected')
    except ValueError as exc:
        raise HTTPException(status_code=404, detail=str(exc)) from exc
