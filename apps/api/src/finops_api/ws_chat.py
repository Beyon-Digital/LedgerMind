"""WebSocket chat router for the Unified FinOps Engine inbound adapter.

This module implements the ``WS_Chat_Router`` perimeter surface. It mounts a
WebSocket endpoint at ``/ws/chat`` that accepts the handshake, keeps the socket
open, and validates/routes each inbound ``ChatEnvelope`` message.

The scaffold favors contract fidelity over business logic: there is no Redis
pub/sub yet, so a successfully validated envelope is simply acknowledged with a
``{"status": "routed"}`` frame. Invalid envelopes receive an error frame and the
socket is deliberately kept open so the client can correct and resend.

Routing rules (per the design's ``routeChatEnvelope`` algorithm):
    * ``scope`` MUST be ``"bridge"`` or ``"dm"``.
    * a ``"bridge"`` envelope MUST carry a non-empty ``routing.tenant_id``.
    * a ``"dm"`` envelope MUST carry a non-empty ``routing.recipient_user_id``.
"""

from __future__ import annotations

import json
from typing import Any

from fastapi import APIRouter, WebSocket, WebSocketDisconnect

__all__ = [
    "router",
    "route_chat_envelope",
    "BRIDGE_SCOPE",
    "DM_SCOPE",
]

router = APIRouter()

#: The two supported envelope scopes.
BRIDGE_SCOPE = "bridge"
DM_SCOPE = "dm"

#: The routing key each scope requires to be present and non-empty.
_SCOPE_ROUTING_KEY = {
    BRIDGE_SCOPE: "tenant_id",
    DM_SCOPE: "recipient_user_id",
}


def _ack(scope: str) -> dict[str, str]:
    """Build a success acknowledgement frame for a routed envelope."""
    return {"status": "routed", "scope": scope}


def _error(detail: str) -> dict[str, str]:
    """Build an error frame; the socket stays open after sending it."""
    return {"status": "error", "detail": detail}


def route_chat_envelope(envelope: Any) -> dict[str, str]:
    """Validate and route a single parsed ``ChatEnvelope``.

    This is the pure core of the router, separated from the WebSocket plumbing
    so it can be exercised directly by property and unit tests.

    Args:
        envelope: The parsed JSON message. Expected to be a mapping containing a
            ``scope`` field and a ``routing`` mapping, but any shape is accepted
            and validated defensively.

    Returns:
        An acknowledgement frame (``{"status": "routed", ...}``) iff ``scope`` is
        a supported value and the scope-required routing key is present and
        non-empty; otherwise an error frame (``{"status": "error", ...}``).
    """
    # Envelope must be a JSON object carrying a ``scope`` field (Requirement 7.6).
    if not isinstance(envelope, dict) or "scope" not in envelope:
        return _error("invalid message envelope")

    scope = envelope.get("scope")

    # Unsupported scope (Requirement 7.4).
    if scope not in _SCOPE_ROUTING_KEY:
        return _error("unsupported scope")

    routing = envelope.get("routing")
    if not isinstance(routing, dict):
        routing = {}

    # Scope-required routing key must be present and non-empty (Requirement 7.5).
    required_key = _SCOPE_ROUTING_KEY[scope]
    routing_value = routing.get(required_key)
    if not isinstance(routing_value, str) or not routing_value:
        return _error(f"{scope} requires {required_key}")

    # Scaffold: echo acknowledgement (no Redis pub/sub yet)
    # (Requirements 7.2, 7.3).
    return _ack(scope)


@router.websocket("/ws/chat")
async def ws_chat(websocket: WebSocket) -> None:
    """Accept the handshake and route subsequent ``ChatEnvelope`` messages.

    The connection is accepted (Requirement 7.1) and kept open for the lifetime
    of the client session. Each text frame is parsed as JSON and routed; both
    acknowledgement and error frames keep the socket open so the client can
    continue sending messages.
    """
    await websocket.accept()

    try:
        while True:
            raw = await websocket.receive_text()

            # Parse JSON; non-JSON payloads yield an error frame but keep the
            # socket open (Requirement 7.6).
            try:
                envelope = json.loads(raw)
            except (json.JSONDecodeError, ValueError):
                await websocket.send_json(_error("invalid message envelope"))
                continue

            await websocket.send_json(route_chat_envelope(envelope))
    except WebSocketDisconnect:
        # Normal client-initiated close; nothing to clean up in the scaffold.
        return
