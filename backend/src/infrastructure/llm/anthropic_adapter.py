from __future__ import annotations

import httpx

from config.settings import settings


class AnthropicAdapter:
    async def complete(self, system_prompt: str, user_message: str, tools: list[dict] | None = None) -> dict:
        if not settings.anthropic_api_key:
            return {'provider': 'anthropic', 'text': ''}
        async with httpx.AsyncClient(timeout=30) as client:
            response = await client.post(
                'https://api.anthropic.com/v1/messages',
                headers={
                    'x-api-key': settings.anthropic_api_key,
                    'anthropic-version': '2023-06-01',
                    'content-type': 'application/json',
                },
                json={
                    'model': settings.anthropic_model,
                    'max_tokens': 512,
                    'system': system_prompt,
                    'messages': [{'role': 'user', 'content': user_message}],
                },
            )
            response.raise_for_status()
            data = response.json()
            parts = data.get('content', [])
            text = ' '.join(part.get('text', '') for part in parts if isinstance(part, dict))
            usage = data.get('usage', {})
            return {
                'provider': 'anthropic',
                'model': settings.anthropic_model,
                'text': text.strip(),
                'input_tokens': usage.get('input_tokens', 0),
                'output_tokens': usage.get('output_tokens', 0),
            }
