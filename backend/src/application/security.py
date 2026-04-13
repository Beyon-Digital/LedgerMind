from __future__ import annotations

import secrets
from datetime import UTC, datetime, timedelta

import bcrypt
import jwt

from application.common import ActorMetadata
from config.settings import settings


class AuthenticationError(ValueError):
    """Raised when a request token or credential payload is invalid."""


class AuthorizationError(ValueError):
    """Raised when an authenticated actor lacks permission for an action."""


def hash_password(password: str) -> str:
    return bcrypt.hashpw(password.encode('utf-8'), bcrypt.gensalt()).decode('utf-8')


def verify_password(password: str, password_hash: str) -> bool:
    return bcrypt.checkpw(password.encode('utf-8'), password_hash.encode('utf-8'))


def _encode(payload: dict, expires_delta: timedelta, token_type: str) -> str:
    now = datetime.now(UTC)
    data = {
        **payload,
        'type': token_type,
        'iat': int(now.timestamp()),
        'exp': int((now + expires_delta).timestamp()),
        'jti': secrets.token_urlsafe(16),
    }
    return jwt.encode(data, settings.jwt_secret, algorithm=settings.jwt_algorithm)


def create_access_token(actor: ActorMetadata) -> str:
    return _encode(
        {
            'sub': actor.user_id,
            'org_id': actor.org_id,
            'entity_ids': actor.entity_ids,
            'roles': actor.roles,
            'email': actor.email,
            'team_id': actor.team_id,
        },
        timedelta(minutes=settings.jwt_expiry_minutes),
        'access',
    )


def create_refresh_token(user_id: str, org_id: str) -> str:
    return _encode({'sub': user_id, 'org_id': org_id}, timedelta(days=settings.refresh_token_expiry_days), 'refresh')


def decode_token(token: str, expected_type: str = 'access') -> dict:
    try:
        payload = jwt.decode(
            token,
            settings.jwt_secret,
            algorithms=[settings.jwt_algorithm],
            options={'require': ['exp', 'iat', 'sub', 'type']},
        )
    except jwt.PyJWTError as exc:
        raise AuthenticationError('Invalid token') from exc
    if payload.get('type') != expected_type:
        raise AuthenticationError('Invalid token type')
    return payload
