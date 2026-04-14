from __future__ import annotations

from fastapi import APIRouter, Depends, Query

from api.dependencies import get_container, require_role
from application.common import ActorMetadata, Role
from application.queries.audit_queries import GetAuditTrailQueryHandler

router = APIRouter(prefix='/audit', tags=['audit'])


@router.get('/')
async def list_audit_log(aggregate_id: str | None = Query(default=None), actor: ActorMetadata = Depends(require_role(Role.ORG_ADMIN, Role.ENTITY_CONTROLLER, Role.TEAM_ACCOUNTANT, Role.AUDIT_READER)), container=Depends(get_container)):
    return await GetAuditTrailQueryHandler(container.event_store).handle({'aggregate_id': aggregate_id})


@router.get('/{aggregate_type}/{aggregate_id}/replay')
async def replay_aggregate(aggregate_type: str, aggregate_id: str, actor: ActorMetadata = Depends(require_role(Role.ORG_ADMIN, Role.ENTITY_CONTROLLER, Role.TEAM_ACCOUNTANT, Role.AUDIT_READER)), container=Depends(get_container)):
    return await container.event_store.replay(aggregate_id, aggregate_type)
