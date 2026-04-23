from __future__ import annotations

from typing import TYPE_CHECKING, Any

import strawberry

if TYPE_CHECKING:
    from api.graphql.context import GraphQLContext


class IsAuthenticated(strawberry.BasePermission):
    """Require a valid JWT actor to be present in the GraphQL context."""

    message = "Authentication required"

    def has_permission(self, source: Any, info: strawberry.Info, **kwargs: Any) -> bool:
        ctx: GraphQLContext = info.context
        return ctx.actor is not None
