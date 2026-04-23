from __future__ import annotations

import asyncio
from collections import defaultdict
from typing import AsyncGenerator


class InMemoryPubSub:
    """Simple in-memory pub/sub using asyncio.Queue per subscriber."""

    def __init__(self) -> None:
        self._subscribers: dict[str, list[asyncio.Queue]] = defaultdict(list)

    async def publish(self, channel: str, message: object) -> None:
        for q in list(self._subscribers.get(channel, [])):
            await q.put(message)

    async def subscribe(self, channel: str) -> AsyncGenerator:
        q: asyncio.Queue = asyncio.Queue()
        self._subscribers[channel].append(q)
        try:
            while True:
                yield await q.get()
        finally:
            try:
                self._subscribers[channel].remove(q)
            except ValueError:
                pass


pubsub = InMemoryPubSub()
