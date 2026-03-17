from fastapi import APIRouter
router = APIRouter(prefix="/ledger", tags=["ledger"])
@router.get("/health")
async def health(): return {"module": "ledger", "status": "ok"}
