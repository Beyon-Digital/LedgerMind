class GetFinancialReportQueryHandler:
    async def handle(self, query: dict) -> dict:
        return {"report": "stub", "query": query}
