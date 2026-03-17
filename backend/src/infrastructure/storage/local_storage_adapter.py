class LocalStorageAdapter:
    async def put(self, key: str, content: bytes) -> str:
        return key
