class OpenAIAdapter:
    async def complete(self, *_args, **_kwargs) -> dict:
        return {"provider": "openai", "text": ""}
