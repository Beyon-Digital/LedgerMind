"""Tests for Phase 1.3–1.5: Chat schema types, mutations, subscriptions, and service."""
from __future__ import annotations

import asyncio
from datetime import UTC, datetime
from typing import Any
from unittest.mock import AsyncMock, MagicMock, patch

import pytest


# ---------------------------------------------------------------------------
# Helpers
# ---------------------------------------------------------------------------


def _execute_sync(query: str, variables: dict | None = None) -> dict[str, Any]:
    from api.graphql.schema import schema

    ctx = MagicMock()
    ctx.actor = None
    ctx.db = MagicMock()

    result = schema.execute_sync(
        query,
        variable_values=variables,
        context_value=ctx,
    )
    return {"data": result.data, "errors": result.errors}


def _get_sdl() -> str:
    from api.graphql.schema import schema
    return schema.as_str()


# ---------------------------------------------------------------------------
# 1.  Chat types implement relay.Node
# ---------------------------------------------------------------------------


CHAT_NODE_TYPES = [
    "Channel",
    "ChannelMember",
    "Message",
    "MessageAttachment",
    "DirectConversation",
    "AuditLogEntry",
]


class TestChatTypesImplementNode:
    @pytest.mark.parametrize("type_name", CHAT_NODE_TYPES)
    def test_type_implements_node(self, type_name: str) -> None:
        sdl = _get_sdl()
        assert f"type {type_name} implements Node" in sdl, (
            f"{type_name} must implement the Relay Node interface"
        )

    @pytest.mark.parametrize("type_name", CHAT_NODE_TYPES)
    def test_type_has_id_field(self, type_name: str) -> None:
        from api.graphql.schema import schema
        type_def = schema.get_type_by_name(type_name)
        assert type_def is not None, f"Type {type_name} not found in schema"
        field_names = {f.name for f in type_def.fields}
        assert "id" in field_names

    def test_presence_is_not_a_node(self) -> None:
        sdl = _get_sdl()
        assert "type Presence implements Node" not in sdl
        assert "type Presence" in sdl

    def test_typing_event_is_not_a_node(self) -> None:
        sdl = _get_sdl()
        assert "type TypingEvent implements Node" not in sdl
        assert "type TypingEvent" in sdl

    def test_message_deleted_event_is_not_a_node(self) -> None:
        sdl = _get_sdl()
        assert "type MessageDeletedEvent implements Node" not in sdl
        assert "type MessageDeletedEvent" in sdl


# ---------------------------------------------------------------------------
# 2.  Enums present in schema
# ---------------------------------------------------------------------------


class TestChatEnums:
    def test_channel_type_enum_present(self) -> None:
        sdl = _get_sdl()
        assert "enum ChannelType" in sdl

    def test_conversation_type_enum_present(self) -> None:
        sdl = _get_sdl()
        assert "enum ConversationType" in sdl

    def test_presence_status_enum_present(self) -> None:
        sdl = _get_sdl()
        assert "enum PresenceStatus" in sdl

    def test_channel_type_values(self) -> None:
        sdl = _get_sdl()
        for val in ("PUBLIC", "PRIVATE", "ANNOUNCEMENT"):
            assert val in sdl

    def test_presence_status_values(self) -> None:
        sdl = _get_sdl()
        for val in ("ONLINE", "AWAY", "OFFLINE"):
            assert val in sdl


# ---------------------------------------------------------------------------
# 3.  Chat mutations exist in schema
# ---------------------------------------------------------------------------


CHAT_MUTATIONS = [
    "createChannel",
    "archiveChannel",
    "joinChannel",
    "leaveChannel",
    "sendMessage",
    "editMessage",
    "deleteMessage",
    "markRead",
]


class TestChatMutations:
    @pytest.mark.parametrize("mutation_name", CHAT_MUTATIONS)
    def test_mutation_exists_in_schema(self, mutation_name: str) -> None:
        sdl = _get_sdl()
        assert mutation_name in sdl, f"Mutation '{mutation_name}' missing from schema"

    def test_create_channel_input_exists(self) -> None:
        sdl = _get_sdl()
        assert "CreateChannelInput" in sdl

    def test_send_message_input_exists(self) -> None:
        sdl = _get_sdl()
        assert "SendMessageInput" in sdl

    def test_create_channel_payload_exists(self) -> None:
        sdl = _get_sdl()
        assert "CreateChannelPayload" in sdl

    def test_send_message_payload_exists(self) -> None:
        sdl = _get_sdl()
        assert "SendMessagePayload" in sdl

    def test_delete_message_payload_exists(self) -> None:
        sdl = _get_sdl()
        assert "DeleteMessagePayload" in sdl

    def test_ping_still_works(self) -> None:
        result = _execute_sync("mutation { ping }")
        assert result["errors"] is None
        assert result["data"] == {"ping": "pong"}


# ---------------------------------------------------------------------------
# 4.  Chat subscriptions exist in schema
# ---------------------------------------------------------------------------


CHAT_SUBSCRIPTIONS = [
    "messageAdded",
    "messageEdited",
    "messageDeleted",
    "typingIndicator",
]


class TestChatSubscriptions:
    @pytest.mark.parametrize("sub_name", CHAT_SUBSCRIPTIONS)
    def test_subscription_exists(self, sub_name: str) -> None:
        sdl = _get_sdl()
        assert sub_name in sdl, f"Subscription '{sub_name}' missing from schema"

    def test_countdown_still_present(self) -> None:
        sdl = _get_sdl()
        assert "countdown" in sdl


# ---------------------------------------------------------------------------
# 5.  Query fields for chat & audit
# ---------------------------------------------------------------------------


class TestChatAndAuditQueries:
    def test_channels_query_present(self) -> None:
        sdl = _get_sdl()
        assert "channels(" in sdl

    def test_channel_query_present(self) -> None:
        sdl = _get_sdl()
        assert "channel(" in sdl

    def test_messages_query_present(self) -> None:
        sdl = _get_sdl()
        assert "messages(" in sdl

    def test_audit_log_query_present(self) -> None:
        sdl = _get_sdl()
        assert "auditLog" in sdl

    def test_channel_connection_type_present(self) -> None:
        sdl = _get_sdl()
        assert "ChannelConnection" in sdl

    def test_message_connection_type_present(self) -> None:
        sdl = _get_sdl()
        assert "MessageConnection" in sdl


# ---------------------------------------------------------------------------
# 6.  ChatService unit tests (mock DB)
# ---------------------------------------------------------------------------


def _make_mock_db(return_rows=None, session_get_return=None):
    """Build a mock DatabasePort whose session() context manager works."""
    db = MagicMock()
    session = AsyncMock()
    session.get = AsyncMock(return_value=session_get_return)
    session.add = MagicMock()
    session.commit = AsyncMock()
    session.refresh = AsyncMock()

    # execute().scalars().all() chain
    if return_rows is not None:
        execute_result = MagicMock()
        execute_result.scalars.return_value.all.return_value = return_rows
        session.execute = AsyncMock(return_value=execute_result)
    else:
        session.execute = AsyncMock()

    # context manager
    cm = AsyncMock()
    cm.__aenter__ = AsyncMock(return_value=session)
    cm.__aexit__ = AsyncMock(return_value=False)
    db.session = MagicMock(return_value=cm)
    return db, session


class TestChatService:
    @pytest.mark.asyncio
    async def test_create_channel_returns_model(self) -> None:
        from application.services.chat_service import ChatService
        from infrastructure.database.models.chat_models import ChatChannelModel

        fake_channel = ChatChannelModel(
            id="ch-1",
            org_id="org-1",
            name="general",
            display_name="General",
            type="PUBLIC",
            is_archived=False,
            created_by="user-1",
            created_at=datetime.now(UTC),
        )
        db, session = _make_mock_db()
        session.refresh = AsyncMock(side_effect=lambda obj: None)

        async def _fake_refresh(obj):
            # copy fake_channel attributes onto obj
            for attr in ["id", "org_id", "name", "display_name", "type", "is_archived", "created_by", "created_at"]:
                setattr(obj, attr, getattr(fake_channel, attr))

        session.refresh = AsyncMock(side_effect=_fake_refresh)

        svc = ChatService(db)
        result = await svc.create_channel(
            org_id="org-1",
            name="general",
            display_name="General",
            type="PUBLIC",
            created_by="user-1",
        )
        assert result.org_id == "org-1"
        assert result.name == "general"

    @pytest.mark.asyncio
    async def test_list_channels_returns_empty_list(self) -> None:
        from application.services.chat_service import ChatService

        db, _ = _make_mock_db(return_rows=[])
        svc = ChatService(db)
        result = await svc.list_channels("org-1")
        assert result == []

    @pytest.mark.asyncio
    async def test_get_channel_returns_none_when_missing(self) -> None:
        from application.services.chat_service import ChatService

        db, _ = _make_mock_db(session_get_return=None)
        svc = ChatService(db)
        result = await svc.get_channel("nonexistent")
        assert result is None

    @pytest.mark.asyncio
    async def test_archive_channel_raises_when_missing(self) -> None:
        from application.services.chat_service import ChatService

        db, _ = _make_mock_db(session_get_return=None)
        svc = ChatService(db)
        with pytest.raises(ValueError, match="not found"):
            await svc.archive_channel("ch-missing", "user-1")

    @pytest.mark.asyncio
    async def test_list_messages_returns_empty_list(self) -> None:
        from application.services.chat_service import ChatService

        db, _ = _make_mock_db(return_rows=[])
        svc = ChatService(db)
        result = await svc.list_messages("ch-1")
        assert result == []

    @pytest.mark.asyncio
    async def test_edit_message_raises_when_missing(self) -> None:
        from application.services.chat_service import ChatService

        db, _ = _make_mock_db(session_get_return=None)
        svc = ChatService(db)
        with pytest.raises(ValueError, match="not found"):
            await svc.edit_message("msg-missing", "user-1", "new content")

    @pytest.mark.asyncio
    async def test_delete_message_raises_when_missing(self) -> None:
        from application.services.chat_service import ChatService

        db, _ = _make_mock_db(session_get_return=None)
        svc = ChatService(db)
        with pytest.raises(ValueError, match="not found"):
            await svc.delete_message("msg-missing", "user-1")


# ---------------------------------------------------------------------------
# 7.  InMemoryPubSub: publish → subscribe delivers messages
# ---------------------------------------------------------------------------


class TestInMemoryPubSub:
    @pytest.mark.asyncio
    async def test_publish_delivers_to_subscriber(self) -> None:
        from api.graphql.pubsub import InMemoryPubSub

        ps = InMemoryPubSub()
        received: list = []

        async def _collect():
            async for msg in ps.subscribe("test:channel"):
                received.append(msg)
                break  # stop after first message

        task = asyncio.create_task(_collect())
        await asyncio.sleep(0)  # let subscriber register
        await ps.publish("test:channel", "hello")
        await asyncio.wait_for(task, timeout=2.0)
        assert received == ["hello"]

    @pytest.mark.asyncio
    async def test_publish_to_unknown_channel_is_noop(self) -> None:
        from api.graphql.pubsub import InMemoryPubSub

        ps = InMemoryPubSub()
        # Should not raise
        await ps.publish("unknown:channel", "msg")

    @pytest.mark.asyncio
    async def test_multiple_subscribers_receive_message(self) -> None:
        from api.graphql.pubsub import InMemoryPubSub

        ps = InMemoryPubSub()
        received_a: list = []
        received_b: list = []

        async def _collect(bucket: list):
            async for msg in ps.subscribe("shared"):
                bucket.append(msg)
                break

        task_a = asyncio.create_task(_collect(received_a))
        task_b = asyncio.create_task(_collect(received_b))
        await asyncio.sleep(0)
        await ps.publish("shared", "broadcast")
        await asyncio.gather(
            asyncio.wait_for(task_a, timeout=2.0),
            asyncio.wait_for(task_b, timeout=2.0),
        )
        assert received_a == ["broadcast"]
        assert received_b == ["broadcast"]

    @pytest.mark.asyncio
    async def test_singleton_pubsub_is_importable(self) -> None:
        from api.graphql.pubsub import pubsub, InMemoryPubSub

        assert isinstance(pubsub, InMemoryPubSub)
