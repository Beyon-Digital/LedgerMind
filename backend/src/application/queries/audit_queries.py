class GetAuditTrailQueryHandler:
    async def handle(self, query: dict) -> dict:
        return {"events": [], "query": query}
