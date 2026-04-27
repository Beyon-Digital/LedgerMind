from __future__ import annotations

from datetime import UTC, datetime
from uuid import uuid4

from application.services.ai_copilot_service import AICopilotService
from application.services.reconciliation_service import ReconciliationService
from workers.ai_pipeline import run_ai_pipeline_task
from workers.bank_sync import run_bank_sync_task, run_bank_webhook_task
from workers.tax_scheduler import run_tax_scheduler_task


class PipelineService:
    _eager_results: dict[str, dict] = {}

    def __init__(self) -> None:
        self._tasks = {
            'ai-suggestions': run_ai_pipeline_task,
            'bank-sync': run_bank_sync_task,
            'bank-webhook': run_bank_webhook_task,
            'tax-deadlines': run_tax_scheduler_task,
        }

    async def run(self, pipeline_name: str, payload: dict) -> dict:
        task = self._tasks.get(pipeline_name)
        if task is None:
            raise ValueError('Unknown pipeline')
        try:
            result = task.delay(payload)
            return {'taskId': result.id, 'status': result.status.lower(), 'pipeline': pipeline_name}
        except Exception:
            eager_id = f'eager-{uuid4()}'
            eager_result = await self._run_eager(pipeline_name, payload)
            self._eager_results[eager_id] = {
                'taskId': eager_id,
                'status': 'completed',
                'pipeline': pipeline_name,
                'result': eager_result,
                'updatedAt': datetime.now(UTC).isoformat(),
            }
            return self._eager_results[eager_id]

    async def get_status(self, task_id: str) -> dict:
        if task_id in self._eager_results:
            return self._eager_results[task_id]
        from workers.celery_app import celery_app
        async_result = celery_app.AsyncResult(task_id)
        payload = {'taskId': task_id, 'status': async_result.status.lower()}
        if async_result.ready():
            payload['result'] = async_result.result
        return payload

    async def _run_eager(self, pipeline_name: str, payload: dict) -> dict:
        from config.adapter_registry import build_container

        container = build_container()
        await container.db.initialise()
        if pipeline_name == 'ai-suggestions':
            return await AICopilotService(container.db, container.llm).generate_transaction_suggestions(payload.get('org_id', ''), payload['entity_id'])
        if pipeline_name == 'bank-sync':
            return await ReconciliationService(container.db).sync_transactions(payload.get('org_id', ''), payload['entity_id'])
        if pipeline_name == 'bank-webhook':
            return await ReconciliationService(container.db).connect_bank(payload.get('org_id', ''), payload['entity_id'], payload.get('provider', 'plaid-webhook'))
        if pipeline_name == 'tax-deadlines':
            return run_tax_scheduler_task.run(payload)
        raise ValueError('Unknown pipeline')
