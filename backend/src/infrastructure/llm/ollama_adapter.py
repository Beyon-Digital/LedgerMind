from __future__ import annotations

import httpx

from config.settings import settings


class OllamaAdapter:
    """LLM adapter for a local Ollama server."""

    async def complete(
        self,
        system_prompt: str,
        user_message: str,
        tools: list[dict] | None = None,
    ) -> dict:
        try:
            async with httpx.AsyncClient(timeout=60) as client:
                response = await client.post(
                    f"{settings.ollama_base_url}/api/chat",
                    json={
                        "model": settings.ollama_model,
                        "stream": False,
                        "messages": [
                            {"role": "system", "content": system_prompt},
                            {"role": "user", "content": user_message},
                        ],
                    },
                )
                response.raise_for_status()
                data = response.json()
                text = (data.get("message") or {}).get("content", "")
                # Ollama does not always return token counts; estimate when absent
                prompt_tokens = data.get("prompt_eval_count") or _estimate_tokens(system_prompt + user_message)
                output_tokens = data.get("eval_count") or _estimate_tokens(text)
                return {
                    "provider": "ollama",
                    "model": settings.ollama_model,
                    "text": text.strip(),
                    "input_tokens": prompt_tokens,
                    "output_tokens": output_tokens,
                }
        except Exception:
            return {
                "provider": "ollama",
                "model": settings.ollama_model,
                "text": "",
                "input_tokens": 0,
                "output_tokens": 0,
            }


def _estimate_tokens(text: str) -> int:
    """Rough token estimate: ~4 chars per token."""
    return max(1, len(text) // 4)
