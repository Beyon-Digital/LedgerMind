from __future__ import annotations

from application.ports.document_signing_port import DocumentSigningPort


class StubSigningAdapter(DocumentSigningPort):
    """Stub signing adapter — returns placeholder responses. Real implementation TBD."""

    async def create_signing_request(
        self,
        document_id: str,
        signers: list[dict],
        document_url: str,
    ) -> dict:
        return {
            "request_id": f"stub-{document_id[:8]}",
            "status": "stub",
            "signing_url": None,
            "signers": signers,
            "message": "Digital signing not yet implemented",
        }

    async def get_signing_status(self, request_id: str) -> dict:
        return {
            "request_id": request_id,
            "status": "stub",
            "message": "Digital signing not yet implemented",
        }

    async def get_signed_document(self, request_id: str) -> bytes:
        return b""
