from fastapi import APIRouter
router = APIRouter(prefix="/payroll", tags=["payroll"])
@router.get("/health")
async def health(): return {"module": "payroll", "status": "ok"}
