from abc import ABC, abstractmethod

class LLMPort(ABC):
    @abstractmethod
    async def complete(self, system_prompt: str, user_message: str, tools: list[dict] | None = None) -> dict:
        # Returns a dict with at minimum 'provider', 'text'.
        # May also include 'input_tokens: int' and 'output_tokens: int' for usage tracking.
        ...
