from __future__ import annotations

import asyncio

from workers.celery_app import celery_app


@celery_app.task(name='workers.ai_pipeline.run_ai_pipeline_task', bind=True, autoretry_for=(Exception,), retry_backoff=True, retry_kwargs={'max_retries': 3})
def run_ai_pipeline_task(self, payload: dict) -> dict:
    from config.adapter_registry import build_container
    from application.services.ai_copilot_service import AICopilotService

    async def _run() -> dict:
        container = build_container()
        await container.db.initialise()
        service = AICopilotService(container.db, container.llm)
        entity_id = payload['entity_id']
        return await service.generate_transaction_suggestions(payload.get('org_id', ''), entity_id)

    return asyncio.run(_run())
