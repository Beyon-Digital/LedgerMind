from __future__ import annotations

from api.graphql.schema import schema

__all__ = ["schema"]
# NOTE: graphql_router is NOT imported here to avoid pulling in database-adapter
# dependencies at package-load time (psycopg etc. are not available in unit tests).
# Import it explicitly where needed: from api.graphql.router import graphql_router
