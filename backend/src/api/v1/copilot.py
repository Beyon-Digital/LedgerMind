from fastapi import APIRouter
from pydantic import BaseModel

from application.commands.copilot_commands import RunCopilotCommandHandler

router = APIRouter(prefix="/copilot", tags=["copilot"])


class CopilotCommand(BaseModel):
    prompt: str
    module: str = "general"


@router.get("/health")
async def health() -> dict[str, str]:
    return {"module": "copilot", "status": "ok"}


@router.post("/commands")
async def run_copilot(payload: CopilotCommand) -> dict:
    handler = RunCopilotCommandHandler()
    return await handler.handle(payload.model_dump())
