class AnthropicAdapter:
    async def complete(self, *_args, **_kwargs) -> dict:
        return {"provider": "anthropic", "text": ""}
