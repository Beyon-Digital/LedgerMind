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
    return await AICopilotService(container.db, container.llm, org_id=actor.org_id, user_id=actor.user_id).list_messages(actor.org_id, entity_id)


@router.post('/chat')
async def chat(
    payload: CopilotChatRequest,
    actor: ActorMetadata = Depends(require_feature('copilot_chat')),
    container=Depends(get_container),
):
    ensure_entity_access(payload.entity_id, actor)
    return await AICopilotService(container.db, container.llm, org_id=actor.org_id, user_id=actor.user_id).chat(
        org_id=actor.org_id, entity_id=payload.entity_id, message=payload.message
    )


@router.get('/suggestions')
async def list_suggestions(
    entity_id: str = Query(...),
    actor: ActorMetadata = Depends(require_role(Role.ORG_ADMIN, Role.ENTITY_CONTROLLER, Role.TEAM_ACCOUNTANT, Role.TEAM_VIEWER)),
    container=Depends(get_container),
):
    ensure_entity_access(entity_id, actor)
    return await AICopilotService(container.db, container.llm, org_id=actor.org_id, user_id=actor.user_id).list_suggestions(actor.org_id, entity_id)


@router.post('/suggestions/{suggestion_id}/approve')
async def approve_suggestion(
    suggestion_id: str,
    actor: ActorMetadata = Depends(require_role(Role.ORG_ADMIN, Role.ENTITY_CONTROLLER, Role.TEAM_ACCOUNTANT)),
    container=Depends(get_container),
):
    try:
        return await AICopilotService(container.db, container.llm, org_id=actor.org_id, user_id=actor.user_id).set_suggestion_status(actor.org_id, suggestion_id, 'approved')
    except ValueError as exc:
        raise HTTPException(status_code=404, detail=str(exc)) from exc


@router.post('/suggestions/{suggestion_id}/reject')
async def reject_suggestion(
    suggestion_id: str,
    actor: ActorMetadata = Depends(require_role(Role.ORG_ADMIN, Role.ENTITY_CONTROLLER, Role.TEAM_ACCOUNTANT)),
    container=Depends(get_container),
):
    try:
        return await AICopilotService(container.db, container.llm, org_id=actor.org_id, user_id=actor.user_id).set_suggestion_status(actor.org_id, suggestion_id, 'rejected')
    except ValueError as exc:
        raise HTTPException(status_code=404, detail=str(exc)) from exc


@router.get('/quick-actions')
async def quick_actions(
    entity_id: str | None = None,
    actor: ActorMetadata = Depends(require_role(Role.ORG_ADMIN, Role.ENTITY_CONTROLLER, Role.TEAM_ACCOUNTANT, Role.TEAM_VIEWER)),
):
    """Return entity-aware quick action suggestions for the AI assistant."""
    return [
        {'id': 'create_invoice', 'label': 'Create an invoice', 'prompt': 'Help me create a new invoice'},
        {'id': 'reconcile', 'label': 'Reconcile transactions', 'prompt': 'Show me unmatched bank transactions'},
        {'id': 'payroll', 'label': 'Run payroll', 'prompt': 'Help me run payroll for this period'},
        {'id': 'tax_review', 'label': 'Review tax liabilities', 'prompt': 'What are my current tax obligations?'},
        {'id': 'cash_flow', 'label': 'Cash flow report', 'prompt': 'Generate a cash flow report'},
        {'id': 'overdue_invoices', 'label': 'Chase overdue invoices', 'prompt': 'Which invoices are overdue?'},
    ]
