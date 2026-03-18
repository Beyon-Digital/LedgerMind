from __future__ import annotations

from abc import ABC, abstractmethod
from datetime import datetime
from typing import Any


class AuditAnchorPort(ABC):
    """Port for anchoring audit trail hashes to an external immutable store (e.g. blockchain)."""

    @abstractmethod
    async def anchor_hash(self, event_hash: str, metadata: dict[str, Any]) -> str:
        """Anchor a hash to the external store. Returns the anchor reference/tx ID."""
        ...

    @abstractmethod
    async def verify_anchor(self, anchor_ref: str, expected_hash: str) -> bool:
        """Verify that an anchor matches the expected hash."""
        ...

    @abstractmethod
    async def get_anchor_proof(self, anchor_ref: str) -> dict[str, Any]:
        """Get the full proof/receipt for an anchored hash."""
        ...

    @abstractmethod
    def provider_name(self) -> str:
        """Return the name of the anchoring provider."""
        ...
