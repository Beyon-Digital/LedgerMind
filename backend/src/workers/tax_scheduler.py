from __future__ import annotations

from datetime import UTC, date, datetime, timedelta

from workers.celery_app import celery_app


@celery_app.task(name='workers.tax_scheduler.run_tax_scheduler_task', bind=True, autoretry_for=(Exception,), retry_backoff=True, retry_kwargs={'max_retries': 3})
def run_tax_scheduler_task(self, payload: dict) -> dict:
    due_date = date.today() + timedelta(days=14)
    return {
        'entityId': payload.get('entity_id'),
        'checkedAt': datetime.now(UTC).isoformat(),
        'deadlines': [
            {
                'id': 'tax-deadline-1',
                'name': 'Quarterly business activity statement',
                'dueDate': due_date.isoformat(),
                'jurisdiction': payload.get('jurisdiction', 'AU'),
                'status': 'due_soon',
            }
        ],
    }
