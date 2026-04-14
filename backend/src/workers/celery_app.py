from __future__ import annotations

from celery import Celery

from config.settings import settings

celery_app = Celery(
    'ledgermind',
    broker=settings.celery_broker_url,
    backend=settings.redis_url,
    include=['workers.ai_pipeline', 'workers.bank_sync', 'workers.tax_scheduler'],
)
celery_app.conf.update(
    task_serializer='json',
    accept_content=['json'],
    result_serializer='json',
    timezone='UTC',
    enable_utc=True,
    task_track_started=True,
    beat_schedule={
        'sync-bank-transactions-hourly': {
            'task': 'workers.bank_sync.run_bank_sync_task',
            'schedule': 3600.0,
            'args': ({'entity_id': 'demo-entity'},),
        },
        'check-tax-deadlines-daily': {
            'task': 'workers.tax_scheduler.run_tax_scheduler_task',
            'schedule': 86400.0,
            'args': ({'entity_id': 'demo-entity'},),
        },
    },
)
