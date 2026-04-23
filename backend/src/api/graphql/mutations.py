from __future__ import annotations

from datetime import datetime
from typing import TYPE_CHECKING

import strawberry
from strawberry import relay

from api.graphql.permissions import IsAuthenticated
from api.graphql.types.chat import (
    Channel,
    ChannelType,
    Message,
    MessageDeletedEvent,
)

if TYPE_CHECKING:
    from api.graphql.context import GraphQLContext


# ------------------------------------------------------------------ #
# Input types                                                          #
# ------------------------------------------------------------------ #


@strawberry.input
class CreateChannelInput:
    org_id: relay.GlobalID
    name: str
    display_name: str
    type: ChannelType = ChannelType.PUBLIC  # type: ignore[assignment]
    description: str | None = None


@strawberry.input
class SendMessageInput:
    channel_id: relay.GlobalID
    content: str
    reply_to_id: relay.GlobalID | None = None


# ------------------------------------------------------------------ #
# Payload types                                                        #
# ------------------------------------------------------------------ #


@strawberry.type
class CreateChannelPayload:
    channel: Channel


@strawberry.type
class SendMessagePayload:
    message: Message


@strawberry.type
class EditMessagePayload:
    message: Message


@strawberry.type
class DeleteMessagePayload:
    message_id: str
    success: bool


@strawberry.type
class MarkReadPayload:
    success: bool


# ------------------------------------------------------------------ #
# Mutation root                                                        #
# ------------------------------------------------------------------ #


@strawberry.type
class Mutation:
    """Root mutation type."""

    @strawberry.mutation
    def ping(self) -> str:
        """Health-check mutation — always returns ``"pong"``."""
        return "pong"

    # ---------------------------------------------------------------- #
    # Chat — channels                                                   #
    # ---------------------------------------------------------------- #

    @strawberry.mutation(permission_classes=[IsAuthenticated])
    async def create_channel(
        self, info: strawberry.Info, input: CreateChannelInput
    ) -> CreateChannelPayload:
        ctx: GraphQLContext = info.context
        actor = ctx.require_actor()
        from application.services.chat_service import ChatService  # noqa: PLC0415

        svc = ChatService(ctx.db)
        channel = await svc.create_channel(
            org_id=input.org_id.node_id,
            name=input.name,
            display_name=input.display_name,
            type=input.type.value,
            description=input.description,
            created_by=actor.user_id,
        )
        return CreateChannelPayload(channel=Channel.from_db(channel))

    @strawberry.mutation(permission_classes=[IsAuthenticated])
    async def archive_channel(
        self, info: strawberry.Info, channel_id: relay.GlobalID
    ) -> Channel:
        ctx: GraphQLContext = info.context
        actor = ctx.require_actor()
        from application.services.chat_service import ChatService  # noqa: PLC0415

        svc = ChatService(ctx.db)
        channel = await svc.archive_channel(channel_id.node_id, actor.user_id)
        return Channel.from_db(channel)

    @strawberry.mutation(permission_classes=[IsAuthenticated])
    async def join_channel(
        self, info: strawberry.Info, channel_id: relay.GlobalID
    ) -> Channel:
        ctx: GraphQLContext = info.context
        actor = ctx.require_actor()
        from application.services.chat_service import ChatService  # noqa: PLC0415

        svc = ChatService(ctx.db)
        await svc.join_channel(channel_id.node_id, actor.user_id)
        channel = await svc.get_channel(channel_id.node_id)
        if channel is None:
            raise ValueError(f"Channel {channel_id.node_id} not found")
        return Channel.from_db(channel)

    @strawberry.mutation(permission_classes=[IsAuthenticated])
    async def leave_channel(
        self, info: strawberry.Info, channel_id: relay.GlobalID
    ) -> bool:
        ctx: GraphQLContext = info.context
        actor = ctx.require_actor()
        from application.services.chat_service import ChatService  # noqa: PLC0415

        svc = ChatService(ctx.db)
        await svc.leave_channel(channel_id.node_id, actor.user_id)
        return True

    # ---------------------------------------------------------------- #
    # Chat — messages                                                    #
    # ---------------------------------------------------------------- #

    @strawberry.mutation(permission_classes=[IsAuthenticated])
    async def send_message(
        self, info: strawberry.Info, input: SendMessageInput
    ) -> SendMessagePayload:
        ctx: GraphQLContext = info.context
        actor = ctx.require_actor()
        from application.services.chat_service import ChatService  # noqa: PLC0415
        from api.graphql.pubsub import pubsub  # noqa: PLC0415

        svc = ChatService(ctx.db)
        reply_id = input.reply_to_id.node_id if input.reply_to_id else None
        message = await svc.send_message(
            org_id=actor.org_id,
            channel_id=input.channel_id.node_id,
            author_id=actor.user_id,
            content=input.content,
            reply_to_id=reply_id,
        )
        msg_obj = Message.from_db(message)
        await pubsub.publish(
            f"channel:{input.channel_id.node_id}:messages", ("added", msg_obj)
        )
        return SendMessagePayload(message=msg_obj)

    @strawberry.mutation(permission_classes=[IsAuthenticated])
    async def edit_message(
        self,
        info: strawberry.Info,
        message_id: relay.GlobalID,
        content: str,
    ) -> EditMessagePayload:
        ctx: GraphQLContext = info.context
        actor = ctx.require_actor()
        from application.services.chat_service import ChatService  # noqa: PLC0415
        from api.graphql.pubsub import pubsub  # noqa: PLC0415

        svc = ChatService(ctx.db)
        message = await svc.edit_message(message_id.node_id, actor.user_id, content)
        msg_obj = Message.from_db(message)
        if message.channel_id:
            await pubsub.publish(
                f"channel:{message.channel_id}:messages", ("edited", msg_obj)
            )
        return EditMessagePayload(message=msg_obj)

    @strawberry.mutation(permission_classes=[IsAuthenticated])
    async def delete_message(
        self, info: strawberry.Info, message_id: relay.GlobalID
    ) -> DeleteMessagePayload:
        ctx: GraphQLContext = info.context
        actor = ctx.require_actor()
        from application.services.chat_service import ChatService  # noqa: PLC0415
        from api.graphql.pubsub import pubsub  # noqa: PLC0415
        from datetime import UTC  # noqa: PLC0415

        svc = ChatService(ctx.db)
        message = await svc.delete_message(message_id.node_id, actor.user_id)
        if message.channel_id:
            event = MessageDeletedEvent(
                message_id=message.id,
                channel_id=message.channel_id,
                deleted_by=actor.user_id,
                deleted_at=message.deleted_at or datetime.now(UTC),
            )
            await pubsub.publish(
                f"channel:{message.channel_id}:messages", ("deleted", event)
            )
        return DeleteMessagePayload(message_id=message.id, success=True)

    @strawberry.mutation(permission_classes=[IsAuthenticated])
    async def mark_read(
        self,
        info: strawberry.Info,
        channel_id: relay.GlobalID,
        message_id: relay.GlobalID,
    ) -> MarkReadPayload:
        ctx: GraphQLContext = info.context
        actor = ctx.require_actor()
        from application.services.chat_service import ChatService  # noqa: PLC0415

        svc = ChatService(ctx.db)
        await svc.mark_read(actor.user_id, channel_id.node_id, message_id.node_id)
        return MarkReadPayload(success=True)

