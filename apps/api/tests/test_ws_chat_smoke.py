"""WebSocket smoke/integration test for the ``/ws/chat`` perimeter (Flow 2).

This exercises the real WebSocket wire protocol end-to-end through the mounted
FastAPI ``app``: it performs the handshake against ``/ws/chat`` (Requirement
7.1), sends a ``"bridge"`` ``ChatEnvelope`` carrying a non-empty
``routing.tenant_id``, and asserts the server returns an acknowledgement frame
with ``status == "routed"`` (Requirement 7.2).

Unlike the property test (which drives the pure ``route_chat_envelope`` core),
this test goes through Starlette's ``TestClient`` WebSocket support so the
handshake, JSON framing, and router mounting are all verified together.

_Validates: Requirements 7.1, 7.2_
"""

from __future__ import annotations

from fastapi.testclient import TestClient

from finops_api.main import app


def test_ws_chat_bridge_envelope_is_routed() -> None:
    """Connecting and sending a valid bridge envelope yields a routed ack."""
    envelope = {
        "action": "publish_message",
        "scope": "bridge",
        "authentication_token": "test-token",
        "routing": {"tenant_id": "tenant-a"},
        "payload": {"message_body": "hello bridge"},
    }

    client = TestClient(app)

    # Handshake to /ws/chat is accepted and the socket stays open (Req 7.1).
    with client.websocket_connect("/ws/chat") as websocket:
        websocket.send_json(envelope)

        # The bridge envelope carries a non-empty tenant_id, so the router
        # acknowledges it with status == "routed" (Req 7.2).
        ack = websocket.receive_json()

    assert ack == {"status": "routed", "scope": "bridge"}
