from __future__ import annotations

from datetime import UTC, datetime
from uuid import uuid4

from sqlalchemy import select

from application.ports.database_port import DatabasePort
from infrastructure.database.models.chat_models import (
    ChatChannelMemberModel,
    ChatChannelModel,
    ChatMessageModel,
    ChatReadStateModel,
)


class ChatService:
    def __init__(self, db: DatabasePort) -> None:
        self._db = db

    async def create_channel(
        self,
        org_id: str,
        name: str,
        display_name: str,
        type: str = "PUBLIC",
        description: str | None = None,
        created_by: str = "",
    ) -> ChatChannelModel:
        async with self._db.session() as session:
            channel = ChatChannelModel(
                id=str(uuid4()),
                org_id=org_id,
                name=name,
                display_name=display_name,
                description=description,
                type=type,
                is_archived=False,
                created_by=created_by,
                created_at=datetime.now(UTC),
            )
            session.add(channel)
            await session.commit()
            await session.refresh(channel)
            return channel

    async def get_channel(self, channel_id: str) -> ChatChannelModel | None:
        async with self._db.session() as session:
            return await session.get(ChatChannelModel, channel_id)

    async def list_channels(self, org_id: str) -> list[ChatChannelModel]:
        async with self._db.session() as session:
            rows = (
                await session.execute(
                    select(ChatChannelModel)
                    .where(ChatChannelModel.org_id == org_id)
                    .order_by(ChatChannelModel.created_at.asc())
                )
            ).scalars().all()
            return list(rows)

    async def archive_channel(
        self, channel_id: str, actor_id: str
    ) -> ChatChannelModel:
        async with self._db.session() as session:
            channel = await session.get(ChatChannelModel, channel_id)
            if channel is None:
                raise ValueError(f"Channel {channel_id} not found")
            if channel.created_by != actor_id:
                raise PermissionError("Only the channel creator can archive this channel.")
            channel.is_archived = True
            channel.archived_at = datetime.now(UTC)
            await session.commit()
            await session.refresh(channel)
            return channel

    async def join_channel(
        self, channel_id: str, user_id: str
    ) -> ChatChannelMemberModel:
        async with self._db.session() as session:
            member = ChatChannelMemberModel(
                id=str(uuid4()),
                channel_id=channel_id,
                user_id=user_id,
                role="MEMBER",
                joined_at=datetime.now(UTC),
            )
            session.add(member)
            await session.commit()
            await session.refresh(member)
            return member

    async def leave_channel(self, channel_id: str, user_id: str) -> None:
        async with self._db.session() as session:
            rows = (
                await session.execute(
                    select(ChatChannelMemberModel)
                    .where(
                        ChatChannelMemberModel.channel_id == channel_id,
                        ChatChannelMemberModel.user_id == user_id,
                        ChatChannelMemberModel.left_at.is_(None),
                    )
                )
            ).scalars().all()
            for member in rows:
                member.left_at = datetime.now(UTC)
            await session.commit()

    async def send_message(
        self,
        org_id: str,
        channel_id: str | None,
        author_id: str,
        content: str,
        reply_to_id: str | None = None,
    ) -> ChatMessageModel:
        async with self._db.session() as session:
            message = ChatMessageModel(
                id=str(uuid4()),
                org_id=org_id,
                channel_id=channel_id,
                conversation_id=None,
                author_id=author_id,
                content=content,
                reply_to_id=reply_to_id,
                thread_count=0,
                created_at=datetime.now(UTC),
            )
            session.add(message)
            await session.commit()
            await session.refresh(message)
            return message

    async def edit_message(
        self, message_id: str, actor_id: str, content: str
    ) -> ChatMessageModel:
        async with self._db.session() as session:
            message = await session.get(ChatMessageModel, message_id)
            if message is None:
                raise ValueError(f"Message {message_id} not found")
            if message.author_id != actor_id:
                raise PermissionError("Only the message author can edit this message.")
            message.content = content
            message.edited_at = datetime.now(UTC)
            await session.commit()
            await session.refresh(message)
            return message

    async def delete_message(
        self, message_id: str, actor_id: str
    ) -> ChatMessageModel:
        async with self._db.session() as session:
            message = await session.get(ChatMessageModel, message_id)
            if message is None:
                raise ValueError(f"Message {message_id} not found")
            if message.author_id != actor_id:
                raise PermissionError("Only the message author can delete this message.")
            message.deleted_at = datetime.now(UTC)
            await session.commit()
            await session.refresh(message)
            return message

    async def mark_read(
        self, user_id: str, channel_id: str, message_id: str
    ) -> None:
        async with self._db.session() as session:
            rows = (
                await session.execute(
                    select(ChatReadStateModel).where(
                        ChatReadStateModel.user_id == user_id,
                        ChatReadStateModel.channel_id == channel_id,
                    )
                )
            ).scalars().all()
            if rows:
                for state in rows:
                    state.last_read_message_id = message_id
                    state.updated_at = datetime.now(UTC)
            else:
                state = ChatReadStateModel(
                    id=str(uuid4()),
                    user_id=user_id,
                    channel_id=channel_id,
                    last_read_message_id=message_id,
                    updated_at=datetime.now(UTC),
                )
                session.add(state)
            await session.commit()

    async def list_messages(
        self, channel_id: str, limit: int = 20
    ) -> list[ChatMessageModel]:
        async with self._db.session() as session:
            rows = (
                await session.execute(
                    select(ChatMessageModel)
                    .where(ChatMessageModel.channel_id == channel_id)
                    .order_by(ChatMessageModel.created_at.desc())
                    .limit(limit)
                )
            ).scalars().all()
            return list(rows)
