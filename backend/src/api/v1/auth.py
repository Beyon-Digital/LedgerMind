from fastapi import APIRouter
from pydantic import BaseModel

router = APIRouter(prefix="/auth", tags=["auth"])


class AuthPayload(BaseModel):
    email: str
    password: str


@router.get("/health")
async def health() -> dict[str, str]:
    return {"module": "auth", "status": "ok"}


@router.post("/login")
async def login(payload: AuthPayload) -> dict[str, str]:
    return {"token": f"demo-token-for:{payload.email}"}


@router.post("/register")
async def register(payload: AuthPayload) -> dict[str, str]:
    return {"user": payload.email}
