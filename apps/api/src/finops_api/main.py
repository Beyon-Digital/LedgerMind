"""FastAPI application assembly for the Unified FinOps Engine inbound adapter.

This module exposes the :data:`app` instance and the unauthenticated
``GET /health`` liveness route, and mounts the GraphQL perimeter at
``POST /graphql``.

The GraphQL context is populated by :func:`get_graphql_context`, which attempts
to resolve a :class:`~finops_api.auth.TenantContext` from the request's bearer
token. Unlike the HTTP Auth_Guard, a missing or invalid token here does *not*
raise — it yields a ``None`` tenant context so that the schema's
``TenantContextRequired`` permission can surface a GraphQL error (rather than an
HTTP 401) for ``tenantId``-bearing operations, per Requirement 6.3.
"""

from contextlib import asynccontextmanager
from typing import AsyncIterator

from fastapi import FastAPI, HTTPException, Request
from strawberry.fastapi import GraphQLRouter

from .auth import TenantContext, _resolve_tenant_context
from .db.config import EngineRegistry, build_registry
from .db.errors import PersistenceConfigError
from .graphql_schema import schema
from .ws_chat import router as ws_chat_router


@asynccontextmanager
async def lifespan(app: FastAPI) -> AsyncIterator[None]:
    """Build the engine registry at startup and dispose it on shutdown.

    The spec-1 :class:`~finops_api.db.config.EngineRegistry` is constructed once
    at application startup via :func:`~finops_api.db.config.build_registry`
    (which reads every connection parameter from the environment, fail-fast) and
    stored on ``app.state.registry`` so the GraphQL ``context_getter`` can inject
    it — and the ``Global_Catalog`` engine — into each request's execution
    context for the DB-backed resolvers. The registry is *not* built at import
    time, so importing this module (or the schema) never requires database
    configuration; only starting the app does.

    On shutdown every pooled connection is released via ``dispose_all``.
    """
    app.state.registry = build_registry()
    try:
        yield
    finally:
        registry: EngineRegistry | None = getattr(app.state, "registry", None)
        if registry is not None:
            await registry.dispose_all()
            app.state.registry = None


app = FastAPI(
    title="Unified FinOps Engine — Inbound Adapter",
    lifespan=lifespan,
)


def _get_registry(request: Request) -> EngineRegistry | None:
    """Return the app's :class:`EngineRegistry`, building it lazily if absent.

    In normal operation the registry is built once by :func:`lifespan` and held
    on ``app.state``. As a fallback (e.g. when the app is exercised without its
    lifespan having run) the registry is built on first use and cached so the
    DB-backed resolvers can still open a tenant-scoped connection. A missing or
    incomplete database configuration yields ``None`` rather than failing
    context construction — operations that do not touch the database (the gRPC
    mutation and the override perimeter) remain serviceable.

    Args:
        request: The incoming HTTP request whose ``app`` holds shared state.

    Returns:
        The shared :class:`EngineRegistry`, or ``None`` when no database
        configuration is available.
    """
    registry: EngineRegistry | None = getattr(request.app.state, "registry", None)
    if registry is None:
        try:
            registry = build_registry()
        except PersistenceConfigError:
            return None
        request.app.state.registry = registry
    return registry


@app.get("/health")
async def health() -> dict[str, str]:
    """Unauthenticated liveness probe.

    This is the only route that does not require a resolved ``TenantContext``
    (Requirement 5.6). It allows orchestrators and load balancers to verify the
    adapter process is up without presenting a bearer token.
    """
    return {"status": "ok"}


async def get_graphql_context(request: Request) -> dict[str, object]:
    """Build the GraphQL execution context for each request.

    Attempts to resolve a :class:`TenantContext` from the ``Authorization``
    bearer token. Any authentication failure is swallowed and recorded as a
    ``None`` tenant context: the GraphQL layer is responsible for converting
    "no tenant context" into a GraphQL error for guarded operations, so the
    perimeter must not short-circuit with an HTTP error here.

    Args:
        request: The incoming HTTP request.

    Returns:
        A context dict carrying the resolved ``tenant_context`` (or ``None``)
        and the originating ``request``.
    """
    tenant_context: TenantContext | None = None
    header = request.headers.get("Authorization")
    if header and header.lower().startswith("bearer "):
        token = header[len("bearer ") :].strip()
        if token:
            try:
                tenant_context = _resolve_tenant_context(token)
            except HTTPException:
                # Missing/invalid/expired token or BOLA violation: leave the
                # context unresolved so guarded resolvers emit a GraphQL error.
                tenant_context = None

    registry = _get_registry(request)
    return {
        "tenant_context": tenant_context,
        "request": request,
        "registry": registry,
        "catalog": registry.global_catalog_engine if registry is not None else None,
    }


# GraphQL endpoint (Strawberry) — the context injects the resolved TenantContext.
graphql_app: GraphQLRouter = GraphQLRouter(schema, context_getter=get_graphql_context)
app.include_router(graphql_app, prefix="/graphql")

# WebSocket chat perimeter (WS_Chat_Router) mounted at /ws/chat (Requirement 7.1).
app.include_router(ws_chat_router)
