class S3Adapter:
    async def put(self, key: str, content: bytes) -> str:
        return key
