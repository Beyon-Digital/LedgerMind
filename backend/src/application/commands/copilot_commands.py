class RunCopilotCommandHandler:
    async def handle(self, command: dict) -> dict:
        return {"status": "accepted", "command": command}
