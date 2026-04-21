from __future__ import annotations

import httpx

from config.settings import settings


class OpenAIAdapter:
    async def complete(self, system_prompt: str, user_message: str, tools: list[dict] | None = None) -> dict:
        if not settings.openai_api_key:
            return {'provider': 'openai', 'text': ''}
        async with httpx.AsyncClient(timeout=30) as client:
            response = await client.post(
                'https://api.openai.com/v1/chat/completions',
                headers={
                    'Authorization': f'Bearer {settings.openai_api_key}',
                    'Content-Type': 'application/json',
                },
                json={
                    'model': settings.openai_model,
                    'messages': [
                        {'role': 'system', 'content': system_prompt},
                        {'role': 'user', 'content': user_message},
                    ],
                    'temperature': 0.2,
                },
            )
            response.raise_for_status()
            data = response.json()
            text = data['choices'][0]['message']['content']
            usage = data.get('usage', {})
            return {
                'provider': 'openai',
                'model': settings.openai_model,
                'text': text.strip(),
                'input_tokens': usage.get('prompt_tokens', 0),
                'output_tokens': usage.get('completion_tokens', 0),
            }
