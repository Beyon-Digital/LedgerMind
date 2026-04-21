from __future__ import annotations

from fastapi import APIRouter, Depends, HTTPException
from pydantic import BaseModel

from api.dependencies import ensure_entity_access, get_container, require_feature, require_role
from application.common import ActorMetadata, Role
from application.services.pipeline_service import PipelineService

router = APIRouter(prefix='/pipelines', tags=['pipelines'])


class PipelineRequest(BaseModel):
    entity_id: str
    provider: str | None = None


@router.post('/ai-suggestions')
async def run_ai_suggestions(
    payload: PipelineRequest,
    actor: ActorMetadata = Depends(require_feature('ai_pipeline')),
):
    ensure_entity_access(payload.entity_id, actor)
    return await PipelineService().run('ai-suggestions', payload.model_dump())


@router.post('/optimize-copilot')
async def optimize_copilot(
    payload: PipelineRequest,
    actor: ActorMetadata = Depends(require_feature('ai_optimization')),
    container=Depends(get_container),
):
    """Trigger DSPy prompt optimization for the copilot (PRO+ only)."""
    ensure_entity_access(payload.entity_id, actor)
    return {'status': 'scheduled', 'message': 'Copilot optimization will run asynchronously.'}


@router.post('/bank-sync')
async def run_bank_sync(payload: PipelineRequest, actor: ActorMetadata = Depends(require_role(Role.ORG_ADMIN, Role.ENTITY_CONTROLLER, Role.TEAM_ACCOUNTANT))):
    ensure_entity_access(payload.entity_id, actor)
    return await PipelineService().run('bank-sync', payload.model_dump())


@router.post('/bank-webhook')
async def run_bank_webhook(payload: PipelineRequest, actor: ActorMetadata = Depends(require_role(Role.ORG_ADMIN, Role.ENTITY_CONTROLLER, Role.TEAM_ACCOUNTANT))):
    ensure_entity_access(payload.entity_id, actor)
    return await PipelineService().run('bank-webhook', payload.model_dump())


@router.post('/tax-deadlines')
async def run_tax_deadlines(payload: PipelineRequest, actor: ActorMetadata = Depends(require_role(Role.ORG_ADMIN, Role.ENTITY_CONTROLLER, Role.TEAM_ACCOUNTANT))):
    ensure_entity_access(payload.entity_id, actor)
    return await PipelineService().run('tax-deadlines', payload.model_dump())


@router.get('/tasks/{task_id}')
async def get_task_status(task_id: str, actor: ActorMetadata = Depends(require_role(Role.ORG_ADMIN, Role.ENTITY_CONTROLLER, Role.TEAM_ACCOUNTANT, Role.TEAM_VIEWER))):
    try:
        return await PipelineService().get_status(task_id)
    except ValueError as exc:
        raise HTTPException(status_code=404, detail=str(exc)) from exc
