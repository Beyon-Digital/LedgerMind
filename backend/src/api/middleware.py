from fastapi import Request

async def request_id_middleware(request: Request, call_next):
    return await call_next(request)
