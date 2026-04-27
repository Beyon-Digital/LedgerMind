from __future__ import annotations

import asyncio

from workers.celery_app import celery_app


@celery_app.task(name='workers.bank_sync.run_bank_sync_task', bind=True, autoretry_for=(Exception,), retry_backoff=True, retry_kwargs={'max_retries': 3})
def run_bank_sync_task(self, payload: dict) -> dict:
    from config.adapter_registry import build_container
    from application.services.reconciliation_service import ReconciliationService

    async def _run() -> dict:
        container = build_container()
        await container.db.initialise()
        service = ReconciliationService(container.db)
        return await service.sync_transactions(payload.get('org_id', ''), payload['entity_id'])

    return asyncio.run(_run())


@celery_app.task(name='workers.bank_sync.run_bank_webhook_task', bind=True, autoretry_for=(Exception,), retry_backoff=True, retry_kwargs={'max_retries': 3})
def run_bank_webhook_task(self, payload: dict) -> dict:
    from config.adapter_registry import build_container
    from application.services.reconciliation_service import ReconciliationService

    async def _run() -> dict:
        container = build_container()
        await container.db.initialise()
        service = ReconciliationService(container.db)
        entity_id = payload['entity_id']
        await service.connect_bank(payload.get('org_id', ''), entity_id, payload.get('provider', 'plaid-webhook'))
        return {'processed': True, 'entityId': entity_id}

    return asyncio.run(_run())
