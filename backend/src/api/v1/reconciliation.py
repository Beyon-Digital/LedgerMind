from fastapi import APIRouter
router = APIRouter(prefix="/reconciliation", tags=["reconciliation"])
@router.get("/health")
async def health(): return {"module": "reconciliation", "status": "ok"}
