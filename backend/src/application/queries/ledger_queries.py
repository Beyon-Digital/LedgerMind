class GetLedgerBalanceQueryHandler:
    async def handle(self, query: dict) -> dict:
        return {"balance": 0, "currency": query.get("currency", "USD")}
