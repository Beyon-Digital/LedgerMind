from __future__ import annotations

from fastapi import Depends
from strawberry.fastapi import GraphQLRouter

from api.graphql.context import GraphQLContext, get_graphql_context
from api.graphql.schema import schema

graphql_router: GraphQLRouter = GraphQLRouter(
    schema,
    context_getter=get_graphql_context,
    # GraphiQL IDE is useful in development; disable via env/config for prod.
    graphql_ide="graphiql",
    # Support both the current graphql-transport-ws and the legacy graphql-ws
    # protocols so older clients keep working.
    subscription_protocols=("graphql-transport-ws", "graphql-ws"),
)
