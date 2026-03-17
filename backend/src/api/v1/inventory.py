from fastapi import APIRouter
router = APIRouter(prefix="/inventory", tags=["inventory"])
@router.get("/health")
async def health(): return {"module": "inventory", "status": "ok"}
