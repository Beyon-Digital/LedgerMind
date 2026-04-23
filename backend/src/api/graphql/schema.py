from __future__ import annotations

import strawberry

from api.graphql.mutations import Mutation
from api.graphql.queries import Query
from api.graphql.subscriptions import Subscription

# Import all types so Strawberry can resolve them via the node(id) interface.
# The imports populate Strawberry's internal type registry; the names are not
# used directly in this module.
import api.graphql.types  # noqa: F401

# Types not directly reachable from root fields must be registered explicitly
# so they appear in the schema SDL and can be resolved via the Node interface.
from api.graphql.types.chat import (
    ChannelMember,
    ConversationType,
    DirectConversation,
    MessageAttachment,
    Presence,
)

schema = strawberry.Schema(
    query=Query,
    mutation=Mutation,
    subscription=Subscription,
    types=[ChannelMember, ConversationType, DirectConversation, MessageAttachment, Presence],
)
