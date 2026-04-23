from __future__ import annotations

import enum
from datetime import datetime
from typing import TYPE_CHECKING, Iterable

import strawberry
from strawberry import relay
from sqlalchemy import select

from infrastructure.database.models.chat_models import (
    ChatAttachmentModel,
    ChatChannelModel,
    ChatChannelMemberModel,
    ChatConversationModel,
    ChatMessageModel,
)

if TYPE_CHECKING:
    from api.graphql.context import GraphQLContext


@strawberry.enum
class ChannelType(enum.Enum):
    PUBLIC = "PUBLIC"
    PRIVATE = "PRIVATE"
    ANNOUNCEMENT = "ANNOUNCEMENT"


@strawberry.enum
class ConversationType(enum.Enum):
    DM = "DM"
    GROUP_DM = "GROUP_DM"


@strawberry.enum
class PresenceStatus(enum.Enum):
    ONLINE = "ONLINE"
    AWAY = "AWAY"
    OFFLINE = "OFFLINE"


@strawberry.type(description="A public, private, or announcement channel within an org.")
class Channel(relay.Node):
    id: relay.NodeID[str]
    org_id: str
    name: str
    display_name: str
    description: str | None
    type: ChannelType
    topic: str | None
    is_archived: bool
    created_by: str
    created_at: datetime
    archived_at: datetime | None

    @classmethod
    async def resolve_nodes(
        cls,
        *,
        info: strawberry.Info,
        node_ids: Iterable[str],
        required: bool = False,
    ) -> list[Channel]:
        ctx: GraphQLContext = info.context
        ids = list(node_ids)
        results: list[Channel] = []
        async with ctx.db.session() as session:
            rows = (
                await session.execute(
                    select(ChatChannelModel).where(ChatChannelModel.id.in_(ids))
                )
            ).scalars().all()
            by_id = {r.id: r for r in rows}
            for nid in ids:
                row = by_id.get(nid)
                if row:
                    results.append(cls.from_db(row))
                elif required:
                    raise ValueError(f"Channel {nid} not found")
        return results

    @classmethod
    def from_db(cls, row: ChatChannelModel) -> Channel:
        return cls(
            id=row.id,
            org_id=row.org_id,
            name=row.name,
            display_name=row.display_name,
            description=row.description,
            type=ChannelType(row.type),
            topic=row.topic,
            is_archived=row.is_archived,
            created_by=row.created_by,
            created_at=row.created_at,
            archived_at=row.archived_at,
        )


@strawberry.type(description="A member of a chat channel.")
class ChannelMember(relay.Node):
    id: relay.NodeID[str]
    channel_id: str
    user_id: str
    role: str
    joined_at: datetime
    left_at: datetime | None

    @classmethod
    async def resolve_nodes(
        cls,
        *,
        info: strawberry.Info,
        node_ids: Iterable[str],
        required: bool = False,
    ) -> list[ChannelMember]:
        ctx: GraphQLContext = info.context
        ids = list(node_ids)
        results: list[ChannelMember] = []
        async with ctx.db.session() as session:
            rows = (
                await session.execute(
                    select(ChatChannelMemberModel).where(ChatChannelMemberModel.id.in_(ids))
                )
            ).scalars().all()
            by_id = {r.id: r for r in rows}
            for nid in ids:
                row = by_id.get(nid)
                if row:
                    results.append(cls.from_db(row))
                elif required:
                    raise ValueError(f"ChannelMember {nid} not found")
        return results

    @classmethod
    def from_db(cls, row: ChatChannelMemberModel) -> ChannelMember:
        return cls(
            id=row.id,
            channel_id=row.channel_id,
            user_id=row.user_id,
            role=row.role,
            joined_at=row.joined_at,
            left_at=row.left_at,
        )


@strawberry.type(description="A chat message in a channel or direct conversation.")
class Message(relay.Node):
    id: relay.NodeID[str]
    org_id: str
    channel_id: str | None
    conversation_id: str | None
    author_id: str
    content: str
    reply_to_id: str | None
    thread_count: int
    edited_at: datetime | None
    deleted_at: datetime | None
    created_at: datetime

    @classmethod
    async def resolve_nodes(
        cls,
        *,
        info: strawberry.Info,
        node_ids: Iterable[str],
        required: bool = False,
    ) -> list[Message]:
        ctx: GraphQLContext = info.context
        ids = list(node_ids)
        results: list[Message] = []
        async with ctx.db.session() as session:
            rows = (
                await session.execute(
                    select(ChatMessageModel).where(ChatMessageModel.id.in_(ids))
                )
            ).scalars().all()
            by_id = {r.id: r for r in rows}
            for nid in ids:
                row = by_id.get(nid)
                if row:
                    results.append(cls.from_db(row))
                elif required:
                    raise ValueError(f"Message {nid} not found")
        return results

    @classmethod
    def from_db(cls, row: ChatMessageModel) -> Message:
        return cls(
            id=row.id,
            org_id=row.org_id,
            channel_id=row.channel_id,
            conversation_id=row.conversation_id,
            author_id=row.author_id,
            content=row.content,
            reply_to_id=row.reply_to_id,
            thread_count=row.thread_count,
            edited_at=row.edited_at,
            deleted_at=row.deleted_at,
            created_at=row.created_at,
        )


@strawberry.type(description="A file attachment associated with a chat message.")
class MessageAttachment(relay.Node):
    id: relay.NodeID[str]
    org_id: str
    message_id: str | None
    filename: str
    mime_type: str
    size_bytes: int
    storage_path: str
    uploaded_by: str
    uploaded_at: datetime
    confirmed_at: datetime | None

    @classmethod
    async def resolve_nodes(
        cls,
        *,
        info: strawberry.Info,
        node_ids: Iterable[str],
        required: bool = False,
    ) -> list[MessageAttachment]:
        ctx: GraphQLContext = info.context
        ids = list(node_ids)
        results: list[MessageAttachment] = []
        async with ctx.db.session() as session:
            rows = (
                await session.execute(
                    select(ChatAttachmentModel).where(ChatAttachmentModel.id.in_(ids))
                )
            ).scalars().all()
            by_id = {r.id: r for r in rows}
            for nid in ids:
                row = by_id.get(nid)
                if row:
                    results.append(cls.from_db(row))
                elif required:
                    raise ValueError(f"MessageAttachment {nid} not found")
        return results

    @classmethod
    def from_db(cls, row: ChatAttachmentModel) -> MessageAttachment:
        return cls(
            id=row.id,
            org_id=row.org_id,
            message_id=row.message_id,
            filename=row.filename,
            mime_type=row.mime_type,
            size_bytes=row.size_bytes,
            storage_path=row.storage_path,
            uploaded_by=row.uploaded_by,
            uploaded_at=row.uploaded_at,
            confirmed_at=row.confirmed_at,
        )


@strawberry.type(description="A direct or group DM conversation between users.")
class DirectConversation(relay.Node):
    id: relay.NodeID[str]
    org_id: str
    type: str
    name: str | None
    created_at: datetime

    @classmethod
    async def resolve_nodes(
        cls,
        *,
        info: strawberry.Info,
        node_ids: Iterable[str],
        required: bool = False,
    ) -> list[DirectConversation]:
        ctx: GraphQLContext = info.context
        ids = list(node_ids)
        results: list[DirectConversation] = []
        async with ctx.db.session() as session:
            rows = (
                await session.execute(
                    select(ChatConversationModel).where(ChatConversationModel.id.in_(ids))
                )
            ).scalars().all()
            by_id = {r.id: r for r in rows}
            for nid in ids:
                row = by_id.get(nid)
                if row:
                    results.append(cls.from_db(row))
                elif required:
                    raise ValueError(f"DirectConversation {nid} not found")
        return results

    @classmethod
    def from_db(cls, row: ChatConversationModel) -> DirectConversation:
        return cls(
            id=row.id,
            org_id=row.org_id,
            type=row.type,
            name=row.name,
            created_at=row.created_at,
        )


@strawberry.type(description="Real-time presence status of a user.")
class Presence:
    user_id: str
    status: PresenceStatus
    last_seen: datetime


@strawberry.type(description="Typing indicator event for a channel.")
class TypingEvent:
    user_id: str
    channel_id: str
    is_typing: bool


@strawberry.type(description="Event fired when a message is soft-deleted.")
class MessageDeletedEvent:
    message_id: str
    channel_id: str
    deleted_by: str
    deleted_at: datetime
