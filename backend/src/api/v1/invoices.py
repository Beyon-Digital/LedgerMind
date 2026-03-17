from fastapi import APIRouter
router = APIRouter(prefix="/invoices", tags=["invoices"])
@router.get("/health")
async def health(): return {"module": "invoices", "status": "ok"}
