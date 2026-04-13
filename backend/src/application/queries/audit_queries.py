from __future__ import annotations


class GetAuditTrailQueryHandler:
    def __init__(self, event_store) -> None:
        self._event_store = event_store

    async def handle(self, query: dict) -> list[dict]:
        return await self._event_store.get_audit_log(query)
