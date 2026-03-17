class PostgresAdapter:
    async def health_check(self) -> bool:
        return True
