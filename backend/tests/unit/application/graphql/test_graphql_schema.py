"""Tests for Phase 1.1–1.2: GraphQL server setup and core domain schema.

These tests verify the schema is wired correctly using Strawberry's built-in
Relay support (``strawberry.relay``).  No live database is required — the
schema is introspected and execution is tested against a mock context.
"""
from __future__ import annotations

import asyncio
from typing import Any
from unittest.mock import AsyncMock, MagicMock, patch

import pytest
import strawberry
from strawberry import relay
from strawberry.test import BaseGraphQLTestClient


# ---------------------------------------------------------------------------
# Helpers
# ---------------------------------------------------------------------------


def _make_schema_introspection() -> str:
    """Return the SDL of the built schema."""
    from api.graphql.schema import schema
    return schema.as_str()


def _execute_sync(query: str, variables: dict | None = None) -> dict[str, Any]:
    """Execute a query against the schema with an unauthenticated context."""
    from api.graphql.schema import schema

    # Minimal mock context — no actor, no real DB.  We use a plain MagicMock so
    # that the GraphQLContext class (which has a psycopg dependency chain) is not
    # imported here.
    ctx = MagicMock()
    ctx.actor = None
    ctx.db = MagicMock()

    result = schema.execute_sync(
        query,
        variable_values=variables,
        context_value=ctx,
    )
    return {"data": result.data, "errors": result.errors}


# ---------------------------------------------------------------------------
# 1.  Schema builds without error
# ---------------------------------------------------------------------------


class TestSchemaBuild:
    def test_schema_builds(self) -> None:
        """Importing the schema module must not raise."""
        from api.graphql.schema import schema  # noqa: F401

    def test_schema_has_query_type(self) -> None:
        from api.graphql.schema import schema
        sdl = schema.as_str()
        assert "type Query" in sdl

    def test_schema_has_mutation_type(self) -> None:
        from api.graphql.schema import schema
        sdl = schema.as_str()
        assert "type Mutation" in sdl

    def test_schema_has_subscription_type(self) -> None:
        from api.graphql.schema import schema
        sdl = schema.as_str()
        assert "type Subscription" in sdl


# ---------------------------------------------------------------------------
# 2.  Relay compliance — Node interface & GlobalID scalar
# ---------------------------------------------------------------------------


class TestRelayCompliance:
    def test_node_interface_present_in_schema(self) -> None:
        from api.graphql.schema import schema
        sdl = schema.as_str()
        assert "interface Node" in sdl

    def test_global_id_scalar_present(self) -> None:
        # Strawberry renders GlobalID as the built-in 'ID' scalar in SDL.
        # Verify by checking that node id fields carry the description Strawberry injects.
        from api.graphql.schema import schema
        sdl = schema.as_str()
        assert "The Globally Unique ID of this object" in sdl

    def test_node_query_field_present(self) -> None:
        from api.graphql.schema import schema
        sdl = schema.as_str()
        # Relay spec: node(id: GlobalID!): Node
        assert "node(" in sdl

    def test_relay_global_id_round_trip(self) -> None:
        """encode → decode must recover the original type name and db id."""
        raw_id = "abc-123"
        gid = relay.GlobalID(type_name="Organisation", node_id=raw_id)
        encoded = str(gid)

        decoded = relay.GlobalID.from_id(encoded)
        assert decoded.type_name == "Organisation"
        assert decoded.node_id == raw_id

    def test_relay_global_id_different_types_produce_different_ids(self) -> None:
        gid_org = str(relay.GlobalID(type_name="Organisation", node_id="1"))
        gid_user = str(relay.GlobalID(type_name="User", node_id="1"))
        assert gid_org != gid_user

    def test_relay_global_id_is_base64(self) -> None:
        import base64
        gid = relay.GlobalID(type_name="Invoice", node_id="inv-001")
        decoded_bytes = base64.b64decode(str(gid))
        assert decoded_bytes == b"Invoice:inv-001"


# ---------------------------------------------------------------------------
# 3.  All domain types implement Node (have id: GlobalID!) in the schema
# ---------------------------------------------------------------------------


NODE_TYPES = [
    "Organisation",
    "LegalEntity",
    "User",
    "OrganisationMembership",
    "Account",
    "JournalEntry",
    "JournalLine",
    "Invoice",
    "PayrollRun",
    "InventoryItem",
    "BankConnection",
    "BankTransaction",
    "CopilotMessage",
    "CopilotSuggestion",
    "TaxFiling",
    "BillingPlan",
    "OrgSubscription",
    "Permission",
    "RolePreset",
    "Member",
]


class TestDomainTypesImplementNode:
    @pytest.mark.parametrize("type_name", NODE_TYPES)
    def test_type_implements_node(self, type_name: str) -> None:
        from api.graphql.schema import schema
        sdl = schema.as_str()
        # Each type must appear with "implements Node"
        assert f"type {type_name} implements Node" in sdl, (
            f"{type_name} must implement the Relay Node interface"
        )

    @pytest.mark.parametrize("type_name", NODE_TYPES)
    def test_type_has_global_id_field(self, type_name: str) -> None:
        from api.graphql.schema import schema
        type_def = schema.get_type_by_name(type_name)
        assert type_def is not None, f"Type {type_name} not found in schema"
        field_names = {f.name for f in type_def.fields}
        assert "id" in field_names, f"{type_name} must have an 'id' field"


# ---------------------------------------------------------------------------
# 4.  Connection / Edge / PageInfo types are present
# ---------------------------------------------------------------------------


class TestConnectionTypes:
    def test_page_info_present(self) -> None:
        from api.graphql.schema import schema
        sdl = schema.as_str()
        assert "type PageInfo" in sdl

    @pytest.mark.parametrize("type_name", [
        "Account",
        "Invoice",
        "JournalEntry",
        "PayrollRun",
        "InventoryItem",
    ])
    def test_connection_type_present(self, type_name: str) -> None:
        from api.graphql.schema import schema
        sdl = schema.as_str()
        assert f"type {type_name}Connection" in sdl

    def test_edges_field_in_connection(self) -> None:
        from api.graphql.schema import schema
        sdl = schema.as_str()
        assert "edges" in sdl

    def test_page_info_has_required_fields(self) -> None:
        from api.graphql.schema import schema
        type_def = schema.get_type_by_name("PageInfo")
        assert type_def is not None
        # Strawberry uses snake_case for Python field names; GraphQL exposes them as camelCase.
        field_names = {f.name for f in type_def.fields}
        assert "has_next_page" in field_names
        assert "has_previous_page" in field_names
        assert "start_cursor" in field_names
        assert "end_cursor" in field_names


# ---------------------------------------------------------------------------
# 5.  Query root fields
# ---------------------------------------------------------------------------


class TestQueryFields:
    def test_me_field_exists(self) -> None:
        from api.graphql.schema import schema
        sdl = schema.as_str()
        assert "me" in sdl

    def test_org_field_exists(self) -> None:
        from api.graphql.schema import schema
        sdl = schema.as_str()
        assert "org" in sdl

    def test_paginated_list_fields_exist(self) -> None:
        from api.graphql.schema import schema
        sdl = schema.as_str()
        expected_fields = [
            "legalEntities",
            "accounts",
            "journalEntries",
            "journalLines",
            "invoices",
            "payrollRuns",
            "inventoryItems",
            "bankConnections",
            "bankTransactions",
            "copilotMessages",
            "copilotSuggestions",
            "taxFilings",
            "billingPlans",
            "orgSubscriptions",
            "permissions",
            "rolePresets",
            "members",
        ]
        for field in expected_fields:
            assert field in sdl, f"Expected query field '{field}' in schema"


# ---------------------------------------------------------------------------
# 6.  Mutation / Subscription roots
# ---------------------------------------------------------------------------


class TestMutationRoot:
    def test_ping_mutation_executes(self) -> None:
        result = _execute_sync("mutation { ping }")
        assert result["errors"] is None
        assert result["data"] == {"ping": "pong"}


class TestSubscriptionRoot:
    def test_countdown_subscription_present(self) -> None:
        from api.graphql.schema import schema
        sdl = schema.as_str()
        assert "countdown" in sdl

    def test_countdown_subscription_yields_values(self) -> None:
        from api.graphql.schema import schema

        ctx = MagicMock()
        ctx.actor = None
        ctx.db = MagicMock()

        async def _collect() -> list[int]:
            results: list[int] = []
            async for result in await schema.subscribe(
                "subscription { countdown(target: 3) }",
                context_value=ctx,
            ):
                if result.data:
                    results.append(result.data["countdown"])
            return results

        values = asyncio.run(_collect())
        assert values == [3, 2, 1, 0]


# ---------------------------------------------------------------------------
# 7.  Permission — unauthenticated requests are rejected
# ---------------------------------------------------------------------------


class TestPermissions:
    def test_me_query_requires_auth(self) -> None:
        result = _execute_sync("{ me { id email } }")
        # Permission error → data field is None or errors list is non-empty
        assert result["errors"] is not None or result["data"].get("me") is None


# ---------------------------------------------------------------------------
# 8.  Context
# ---------------------------------------------------------------------------


class TestGraphQLContext:
    def test_require_actor_raises_when_no_actor(self) -> None:
        # Import GraphQLContext here — context.py no longer pulls in psycopg at module level.
        from api.graphql.context import GraphQLContext
        ctx = GraphQLContext(actor=None, db=MagicMock())
        with pytest.raises(PermissionError, match="Authentication required"):
            ctx.require_actor()

    def test_require_actor_returns_actor_when_present(self) -> None:
        from api.graphql.context import GraphQLContext
        from application.common import ActorMetadata

        actor = ActorMetadata(
            user_id="u1",
            org_id="o1",
            entity_ids=["e1"],
            roles=["org:admin"],
            email="test@example.com",
        )
        ctx = GraphQLContext(actor=actor, db=MagicMock())
        assert ctx.require_actor() is actor
