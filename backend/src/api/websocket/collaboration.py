from fastapi import APIRouter, WebSocket, WebSocketDisconnect

router = APIRouter(prefix="/ws", tags=["websocket"])


@router.websocket("/collaboration/{entity_id}")
async def collaboration_socket(websocket: WebSocket, entity_id: str) -> None:
    await websocket.accept()
    await websocket.send_json({"type": "connected", "entity_id": entity_id})
    try:
        while True:
            payload = await websocket.receive_json()
            await websocket.send_json({"type": "ack", "entity_id": entity_id, "payload": payload})
    except WebSocketDisconnect:
        return
