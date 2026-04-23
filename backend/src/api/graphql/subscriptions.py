from __future__ import annotations

from typing import TYPE_CHECKING, AsyncGenerator

import strawberry
from sqlalchemy import select
from strawberry import relay

from api.graphql.permissions import IsAuthenticated
from api.graphql.types.chat import Message, MessageDeletedEvent, TypingEvent

if TYPE_CHECKING:
    from api.graphql.context import GraphQLContext


async def _assert_channel_access(ctx: GraphQLContext, channel_id_str: str) -> None:
    """Raise PermissionError if the actor cannot access the given channel."""
    from infrastructure.database.models.chat_models import ChatChannelModel  # noqa: PLC0415

    actor = ctx.require_actor()
    async with ctx.db.session() as session:
        row = (
            await session.execute(
                select(ChatChannelModel).where(
                    ChatChannelModel.id == channel_id_str,
                    ChatChannelModel.org_id == actor.org_id,
                )
            )
        ).scalar_one_or_none()
    if row is None:
        raise PermissionError("Channel not found or access denied.")


@strawberry.type
class Subscription:
    """Root subscription type."""

    @strawberry.subscription
    async def countdown(self, target: int = 0) -> AsyncGenerator[int, None]:
        """Count down from ``target`` to 0, yielding each value."""
        for i in range(target, -1, -1):
            yield i

    # ---------------------------------------------------------------- #
    # Chat subscriptions                                                 #
    # ---------------------------------------------------------------- #

    @strawberry.subscription(permission_classes=[IsAuthenticated])
    async def message_added(
        self, info: strawberry.Info, channel_id: relay.GlobalID
    ) -> AsyncGenerator[Message, None]:
        """Yields new messages posted to a channel."""
        from api.graphql.pubsub import pubsub  # noqa: PLC0415

        ctx: GraphQLContext = info.context
        await _assert_channel_access(ctx, channel_id.node_id)

        async for event in pubsub.subscribe(f"channel:{channel_id.node_id}:messages"):
            kind, payload = event
            if kind == "added":
                yield payload

    @strawberry.subscription(permission_classes=[IsAuthenticated])
    async def message_edited(
        self, info: strawberry.Info, channel_id: relay.GlobalID
    ) -> AsyncGenerator[Message, None]:
        """Yields messages that have been edited in a channel."""
        from api.graphql.pubsub import pubsub  # noqa: PLC0415

        ctx: GraphQLContext = info.context
        await _assert_channel_access(ctx, channel_id.node_id)

        async for event in pubsub.subscribe(f"channel:{channel_id.node_id}:messages"):
            kind, payload = event
            if kind == "edited":
                yield payload

    @strawberry.subscription(permission_classes=[IsAuthenticated])
    async def message_deleted(
        self, info: strawberry.Info, channel_id: relay.GlobalID
    ) -> AsyncGenerator[MessageDeletedEvent, None]:
        """Yields deletion events for messages in a channel."""
        from api.graphql.pubsub import pubsub  # noqa: PLC0415

        ctx: GraphQLContext = info.context
        await _assert_channel_access(ctx, channel_id.node_id)

        async for event in pubsub.subscribe(f"channel:{channel_id.node_id}:messages"):
            kind, payload = event
            if kind == "deleted":
                yield payload

    @strawberry.subscription(permission_classes=[IsAuthenticated])
    async def typing_indicator(
        self, info: strawberry.Info, channel_id: relay.GlobalID
    ) -> AsyncGenerator[TypingEvent, None]:
        """Yields typing indicator events for a channel."""
        from api.graphql.pubsub import pubsub  # noqa: PLC0415

        ctx: GraphQLContext = info.context
        await _assert_channel_access(ctx, channel_id.node_id)

        async for event in pubsub.subscribe(
            f"channel:{channel_id.node_id}:typing"
        ):
            yield event
