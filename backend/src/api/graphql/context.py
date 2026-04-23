from __future__ import annotations

from fastapi import Request
from strawberry.fastapi import BaseContext

from application.common import ActorMetadata
from application.ports.database_port import DatabasePort


class GraphQLContext(BaseContext):
    """Strawberry context injected into every resolver via ``info.context``."""

    def __init__(self, actor: ActorMetadata | None, db: DatabasePort) -> None:
        super().__init__()
        self.actor = actor
        self.db = db

    def require_actor(self) -> ActorMetadata:
        """Return the authenticated actor or raise a permission error."""
        if self.actor is None:
            raise PermissionError("Authentication required")
        return self.actor


async def get_graphql_context(request: Request) -> GraphQLContext:
    """FastAPI dependency that builds the GraphQL context for each request.

    ``build_container`` is imported lazily to avoid pulling in database-adapter
    dependencies (psycopg etc.) at module load time, which allows unit tests to
    import the schema without a live database present.
    """
    from config.adapter_registry import build_container  # noqa: PLC0415

    container = build_container()
    actor: ActorMetadata | None = getattr(request.state, "actor", None)
    return GraphQLContext(actor=actor, db=container.db)