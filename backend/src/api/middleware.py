from __future__ import annotations

from collections import defaultdict, deque
from datetime import UTC, datetime, timedelta

from fastapi import Request
from starlette.middleware.base import BaseHTTPMiddleware
from starlette.responses import JSONResponse

from application.common import ActorMetadata
from application.security import AuthenticationError, decode_token


class JWTAuthMiddleware(BaseHTTPMiddleware):
    async def dispatch(self, request: Request, call_next):
        authorization = request.headers.get('Authorization')
        if authorization and authorization.startswith('Bearer '):
            try:
                payload = decode_token(authorization.split(' ', 1)[1])
            except AuthenticationError:
                return JSONResponse({'detail': 'Invalid token'}, status_code=401)
            request.state.actor = ActorMetadata(
                user_id=payload['sub'],
                org_id=payload['org_id'],
                entity_ids=list(payload.get('entity_ids', [])),
                roles=list(payload.get('roles', [])),
                email=payload.get('email', ''),
                team_id=payload.get('team_id'),
            )
        return await call_next(request)


class EntityScopeMiddleware(BaseHTTPMiddleware):
    async def dispatch(self, request: Request, call_next):
        actor = getattr(request.state, 'actor', None)
        entity_id = request.query_params.get('entity_id')
        if actor and entity_id and entity_id not in actor.entity_ids:
            return JSONResponse({'detail': 'Entity is outside user scope'}, status_code=403)
        return await call_next(request)


class RateLimitMiddleware(BaseHTTPMiddleware):
    _requests: dict[str, deque[datetime]] = defaultdict(deque)

    async def dispatch(self, request: Request, call_next):
        key = request.headers.get('Authorization') or (request.client.host if request.client else 'anonymous')
        path = request.url.path
        is_ai_route = '/copilot/' in path or '/pipelines/ai' in path or '/pipelines/optimize' in path
        limit = 100
        if is_ai_route:
            actor = getattr(request.state, 'actor', None)
            if actor:
                # Default AI route limit; per-tier enforcement is in require_feature
                limit = 60
            else:
                limit = 20
        window = timedelta(minutes=1)
        now = datetime.now(UTC)
        bucket = self._requests[key]
        while bucket and now - bucket[0] > window:
            bucket.popleft()
        if len(bucket) >= limit:
            return JSONResponse({'detail': 'Rate limit exceeded'}, status_code=429)
        bucket.append(now)
        return await call_next(request)
