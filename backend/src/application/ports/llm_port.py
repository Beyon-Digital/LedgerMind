from abc import ABC, abstractmethod

class LLMPort(ABC):
    @abstractmethod
    async def complete(self, system_prompt: str, user_message: str, tools: list[dict] | None = None) -> dict: ...
