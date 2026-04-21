from abc import ABC, abstractmethod


class DocumentSigningPort(ABC):
    """Port for digital document signing (e-signature) integrations."""

    @abstractmethod
    async def create_signing_request(
        self,
        document_id: str,
        signers: list[dict],
        document_url: str,
    ) -> dict:
        """Create a signing request. Returns {request_id, status, signing_url, ...}"""
        ...

    @abstractmethod
    async def get_signing_status(self, request_id: str) -> dict:
        """Return current status of a signing request."""
        ...

    @abstractmethod
    async def get_signed_document(self, request_id: str) -> bytes:
        """Download the signed document bytes."""
        ...
