from __future__ import annotations

from fastapi import Depends, Header, HTTPException, Request
from sqlalchemy import select

from application.common import ActorMetadata, Role
from application.feature_flags import get_flags_for_tier
from application.security import AuthenticationError, decode_token
from config.adapter_registry import build_container
from infrastructure.database.models.auth_models import OrganisationModel


async def get_container():
    return build_container()


async def get_current_actor(request: Request, authorization: str | None = Header(default=None)) -> ActorMetadata:
    actor = getattr(request.state, 'actor', None)
    if actor is not None:
        return actor
    if not authorization or not authorization.startswith('Bearer '):
        raise HTTPException(status_code=401, detail='Authentication required')
    try:
        payload = decode_token(authorization.split(' ', 1)[1])
    except AuthenticationError as exc:
        raise HTTPException(status_code=401, detail=str(exc)) from exc
    actor = ActorMetadata(
        user_id=payload['sub'],
        org_id=payload['org_id'],
        entity_ids=list(payload.get('entity_ids', [])),
        roles=list(payload.get('roles', [])),
        email=payload.get('email', ''),
        team_id=payload.get('team_id'),
    )
    request.state.actor = actor
    return actor


async def get_optional_actor(request: Request, authorization: str | None = Header(default=None)) -> ActorMetadata | None:
    if not authorization:
        return None
    return await get_current_actor(request, authorization)


def require_role(*roles: str):
    async def dependency(actor: ActorMetadata = Depends(get_current_actor)) -> ActorMetadata:
        if not actor.has_any_role(*roles):
            raise HTTPException(status_code=403, detail='Insufficient permissions')
        return actor
    return dependency


def ensure_entity_access(entity_id: str, actor: ActorMetadata) -> None:
    if not actor.can_access_entity(entity_id):
        raise HTTPException(status_code=403, detail='Entity is outside user scope')


def require_feature(feature_name: str):
    """FastAPI dependency factory that gates a route behind a subscription feature."""
    async def dependency(
        actor: ActorMetadata = Depends(get_current_actor),
        container=Depends(get_container),
    ) -> ActorMetadata:
        async with container.db.session() as session:
            org = await session.get(OrganisationModel, actor.org_id)
            tier = (org.subscription_tier if org else 'starter') or 'starter'
        flags = get_flags_for_tier(tier)
        if not getattr(flags, feature_name, False):
            required = _min_tier_for(feature_name)
            raise HTTPException(
                status_code=402,
                detail={
                    'feature': feature_name,
                    'required_tier': required,
                    'current_tier': tier,
                },
            )
        return actor
    return dependency


def _min_tier_for(feature_name: str) -> str:
    """Return the minimum tier that enables a given feature."""
    from application.common import SubscriptionTier
    from application.feature_flags import _TIER_FLAGS
    for tier in [SubscriptionTier.STARTER, SubscriptionTier.GROWTH, SubscriptionTier.PRO, SubscriptionTier.ENTERPRISE]:
        if getattr(_TIER_FLAGS.get(tier, object()), feature_name, False):
            return tier
    return SubscriptionTier.ENTERPRISE
