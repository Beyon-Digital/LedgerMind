class PipelineService:
    async def run(self, payload: dict) -> dict:
        return {"status": "queued", "payload": payload}
