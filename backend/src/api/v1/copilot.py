from fastapi import APIRouter
router = APIRouter(prefix="/copilot", tags=["copilot"])
@router.get("/health")
async def health(): return {"module": "copilot", "status": "ok"}
