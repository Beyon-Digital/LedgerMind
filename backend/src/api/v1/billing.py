from __future__ import annotations

from fastapi import APIRouter, Depends
from sqlalchemy import select

from api.dependencies import get_container, require_role
from application.common import ActorMetadata, Role
from application.services.token_usage_service import TokenUsageService
from infrastructure.database.models.auth_models import OrganisationModel

router = APIRouter(prefix='/billing', tags=['billing'])


@router.get('/usage')
async def get_usage(
    actor: ActorMetadata = Depends(require_role(Role.ORG_ADMIN)),
    container=Depends(get_container),
):
    """Return current month AI token usage and quota for the acting org."""
    async with container.db.session() as session:
        org = await session.get(OrganisationModel, actor.org_id)
        tier = (org.subscription_tier if org else 'starter') or 'starter'
    service = TokenUsageService(container.db)
    return await service.get_usage_summary(actor.org_id, tier)
