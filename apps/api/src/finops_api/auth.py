"""JWT decoding and tenant-context authorization (the BOLA boundary).

This module implements the ``Auth_Guard`` perimeter for the FastAPI inbound
adapter. :func:`get_tenant_context` is a FastAPI dependency that decodes and
verifies the bearer JWT, enforces token expiry, and resolves a
:class:`TenantContext` against the token's declared ``tenant_mappings``.

The guard is the platform's defense against Broken Object Level Authorization
(BOLA): an authenticated user may only obtain a context for a tenant they are
explicitly mapped to. Resolution is a pure function of the token — it reads the
signing secret from the environment and mutates no global state.

Security:
    ``JWT_SIGNING_SECRET`` is read from the environment (Azure Key Vault in
    production) and is never hardcoded. The PRD's inline literal secret is a
    documentation placeholder and MUST NOT be copied here.
"""

from __future__ import annotations

import os
from dataclasses import dataclass, field

import jwt
from fastapi import Depends, HTTPException, status
from fastapi.security import HTTPAuthorizationCredentials, HTTPBearer

__all__ = [
    "TenantMapping",
    "TenantContext",
    "get_tenant_context",
]

#: Environment variable holding the HS256 signing secret used to verify tokens.
JWT_SIGNING_SECRET_ENV = "JWT_SIGNING_SECRET"

#: The single supported signing algorithm for the scaffold perimeter.
JWT_ALGORITHM = "HS256"

# ``auto_error=False`` so that a missing or empty Authorization header is
# surfaced to this module as ``None`` rather than triggering FastAPI's default
# 403 response. The guard maps the missing-credentials case to 401 itself
# (Requirement 5.7).
_bearer = HTTPBearer(auto_error=False)


@dataclass(frozen=True)
class TenantMapping:
    """A single tenant the bearer's subject is authorized to act within.

    Attributes:
        tenant_id: The tenant identifier this mapping grants access to.
        schema_name: The per-tenant database schema bound to the mapping.
        scopes: The granted RBAC scopes for the active mapping (used by future
            authorization checks).
    """

    tenant_id: str
    schema_name: str
    scopes: list[str] = field(default_factory=list)


@dataclass(frozen=True)
class TenantContext:
    """The decoded, validated authorization context for a request.

    ``tenant_id`` always equals the token's ``active_tenant_context`` and is
    guaranteed to be present among the token's ``tenant_mappings`` (otherwise
    the guard raises 403 before constructing this context).

    Attributes:
        user_id: The token subject (``sub`` claim).
        tenant_id: The active, validated tenant identifier.
        schema_name: The schema taken from the resolved tenant mapping.
        scopes: The scopes taken from the resolved tenant mapping.
    """

    user_id: str
    tenant_id: str
    schema_name: str
    scopes: list[str] = field(default_factory=list)


def _unauthorized(detail: str) -> HTTPException:
    """Build a 401 error for authentication failures (bad/missing token)."""
    return HTTPException(
        status_code=status.HTTP_401_UNAUTHORIZED,
        detail=detail,
        headers={"WWW-Authenticate": "Bearer"},
    )


def _forbidden(detail: str) -> HTTPException:
    """Build a 403 error for the BOLA tenant-context violation."""
    return HTTPException(status_code=status.HTTP_403_FORBIDDEN, detail=detail)


def _resolve_tenant_context(token: str) -> TenantContext:
    """Resolve a :class:`TenantContext` from a raw bearer JWT string.

    This is the pure core of the guard, separated from FastAPI's request
    plumbing so it can be exercised directly by property and unit tests.

    Args:
        token: The raw (non-empty) bearer JWT string.

    Returns:
        A :class:`TenantContext` whose ``tenant_id`` is present in the token's
        ``tenant_mappings``.

    Raises:
        HTTPException: 401 if the signature is invalid, the token is malformed,
            or the token is expired (checked before mapping resolution). 403 if
            ``active_tenant_context`` is not among the user's mappings.
    """
    secret = os.environ.get(JWT_SIGNING_SECRET_ENV)
    if not secret:
        # A missing signing secret is a server misconfiguration, not a client
        # authentication problem; surface it as 500 rather than 401.
        raise HTTPException(
            status_code=status.HTTP_500_INTERNAL_SERVER_ERROR,
            detail="JWT signing secret is not configured",
        )

    # Step 1: Verify signature, decode, and enforce expiry. PyJWT validates the
    # ``exp`` claim (raising ExpiredSignatureError) when it is present; we also
    # require ``exp`` so that tokens without an expiry are rejected as malformed.
    try:
        payload = jwt.decode(
            token,
            secret,
            algorithms=[JWT_ALGORITHM],
            options={"require": ["exp"]},
        )
    except jwt.ExpiredSignatureError as exc:
        raise _unauthorized("Token has expired") from exc
    except jwt.InvalidTokenError as exc:
        # Covers invalid signatures, malformed tokens, and a missing ``exp``.
        raise _unauthorized("Invalid token signature") from exc

    # Step 2: Extract claims required for BOLA resolution.
    user_id = payload.get("sub")
    active = payload.get("active_tenant_context")
    raw_mappings = payload.get("tenant_mappings")
    if user_id is None or active is None or not isinstance(raw_mappings, list):
        raise _unauthorized("Malformed token claims")

    # Step 3: Enforce the BOLA boundary — select the FIRST mapping whose
    # tenant_id equals the active context and never let a later entry override
    # it. ``matched`` stays None until the first equality, after which we break.
    matched: TenantMapping | None = None
    for entry in raw_mappings:
        if not isinstance(entry, dict):
            continue
        if entry.get("tenant_id") == active:
            matched = TenantMapping(
                tenant_id=active,
                schema_name=entry.get("schema_name", ""),
                scopes=list(entry.get("scopes", [])),
            )
            break

    if matched is None:
        raise _forbidden("Security Context Violation")

    # Step 4: Build the context purely from the resolved mapping.
    return TenantContext(
        user_id=user_id,
        tenant_id=matched.tenant_id,
        schema_name=matched.schema_name,
        scopes=matched.scopes,
    )


async def get_tenant_context(
    credentials: HTTPAuthorizationCredentials | None = Depends(_bearer),
) -> TenantContext:
    """FastAPI dependency that yields the authenticated tenant context.

    Decodes and verifies the bearer JWT (HS256), enforces its expiry, and
    resolves a :class:`TenantContext` against the token's ``tenant_mappings``.

    Args:
        credentials: The parsed ``Authorization: Bearer <token>`` credentials,
            or ``None`` when the header is absent.

    Returns:
        The resolved :class:`TenantContext` for the request.

    Raises:
        HTTPException: 401 when the bearer token is missing/empty, malformed,
            improperly signed, or expired. 403 when the active tenant context is
            not among the user's mappings (BOLA boundary).
    """
    if credentials is None or not credentials.credentials:
        raise _unauthorized("Missing bearer token")

    return _resolve_tenant_context(credentials.credentials)
