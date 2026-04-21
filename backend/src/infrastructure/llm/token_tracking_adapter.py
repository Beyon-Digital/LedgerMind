from __future__ import annotations

from datetime import UTC, datetime
from uuid import uuid4

from sqlalchemy import select

from infrastructure.database.models.copilot_models import AITokenUsageModel


class TokenTrackingAdapter:
    """Wraps any LLM adapter and persists token usage to the DB."""

    def __init__(self, inner, db) -> None:
        self._inner = inner
        self._db = db

    async def complete(
        self,
        system_prompt: str,
        user_message: str,
        tools: list[dict] | None = None,
        *,
        org_id: str = "",
        entity_id: str = "",
        user_id: str = "",
        feature: str = "copilot_chat",
    ) -> dict:
        result = await self._inner.complete(system_prompt, user_message, tools)
        input_tokens = int(result.get("input_tokens") or 0)
        output_tokens = int(result.get("output_tokens") or 0)
        if org_id and (input_tokens or output_tokens):
            record = AITokenUsageModel(
                id=str(uuid4()),
                org_id=org_id,
                entity_id=entity_id or None,
                user_id=user_id or None,
                feature=feature,
                provider=result.get("provider", ""),
                model=result.get("model", ""),
                input_tokens=input_tokens,
                output_tokens=output_tokens,
                total_tokens=input_tokens + output_tokens,
            )
            try:
                async with self._db.session() as session:
                    session.add(record)
                    await session.commit()
            except Exception:
                pass  # never fail the caller due to tracking errors
        return result
