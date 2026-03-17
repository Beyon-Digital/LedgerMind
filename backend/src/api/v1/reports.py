from fastapi import APIRouter, Depends

from api.dependencies import get_event_store
from application.queries.audit_queries import GetAuditTrailQueryHandler
from application.queries.report_queries import GetFinancialReportQueryHandler

router = APIRouter(prefix="/reports", tags=["reports"])


@router.get("/health")
async def health() -> dict[str, str]:
    return {"module": "reports", "status": "ok"}


@router.get("/trial-balance")
async def trial_balance(currency: str = "USD", event_store=Depends(get_event_store)) -> dict:
    handler = GetFinancialReportQueryHandler(event_store=event_store)
    return await handler.handle({"currency": currency})


@router.get("/audit-trail")
async def audit_trail(limit: int = 100, event_store=Depends(get_event_store)) -> dict:
    handler = GetAuditTrailQueryHandler(event_store=event_store)
    return await handler.handle({"limit": limit})
