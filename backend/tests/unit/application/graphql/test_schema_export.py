"""Tests that the schema SDL can be exported and is valid."""
from __future__ import annotations

from graphql import parse


def test_schema_exports_valid_sdl():
    """Schema should export as valid SDL without raising."""
    from api.graphql.schema import schema
    sdl = schema.as_str()
    assert "type Query" in sdl
    assert "type Mutation" in sdl
    assert "type Subscription" in sdl


def test_schema_has_node_interface():
    from api.graphql.schema import schema
    sdl = schema.as_str()
    assert "interface Node" in sdl


def test_schema_has_chat_types():
    from api.graphql.schema import schema
    sdl = schema.as_str()
    assert "Channel" in sdl
    assert "Message" in sdl


def test_schema_has_send_message_mutation():
    from api.graphql.schema import schema
    sdl = schema.as_str()
    assert "sendMessage" in sdl


def test_schema_has_subscriptions():
    from api.graphql.schema import schema
    sdl = schema.as_str()
    assert "messageAdded" in sdl


def test_schema_sdl_is_parseable_graphql():
    """The exported SDL should be valid GraphQL that graphql-core can parse."""
    from api.graphql.schema import schema
    sdl = schema.as_str()
    parsed = parse(sdl)
    assert parsed is not None


def test_schema_has_audit_log_type():
    from api.graphql.schema import schema
    sdl = schema.as_str()
    assert "AuditLogEntry" in sdl


def test_schema_has_billing_types():
    from api.graphql.schema import schema
    sdl = schema.as_str()
    assert "BillingPlan" in sdl or "billingPlans" in sdl
