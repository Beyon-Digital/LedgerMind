from application.ports.event_store_port import EventStorePort


class GetAuditTrailQueryHandler:
    def __init__(self, event_store: EventStorePort):
        self.event_store = event_store

    async def handle(self, query: dict) -> dict:
        events = await self.event_store.get_audit_log(query)
        limit = int(query.get("limit", 100))
        return {"events": events[:limit]}
