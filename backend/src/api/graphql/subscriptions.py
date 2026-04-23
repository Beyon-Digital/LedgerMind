from __future__ import annotations

from typing import AsyncGenerator

import strawberry


@strawberry.type
class Subscription:
    """Root subscription type.

    Real-time subscriptions (chat messages, presence changes, pipeline events)
    are added in Phase 1.3–1.4.  A ``countdown`` subscription is provided here
    so the subscription root is a valid non-empty type and WebSocket transport
    is exercised in tests.
    """

    @strawberry.subscription
    async def countdown(self, target: int = 0) -> AsyncGenerator[int, None]:
        """Count down from ``target`` to 0, yielding each value.

        Primarily used to verify WebSocket / subscription transport is wired.
        """
        for i in range(target, -1, -1):
            yield i
