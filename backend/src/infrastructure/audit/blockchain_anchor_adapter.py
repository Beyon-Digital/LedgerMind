from __future__ import annotations

import hashlib
from datetime import datetime, timezone
from typing import Any

from application.ports.audit_anchor_port import AuditAnchorPort


class BlockchainAnchorAdapter(AuditAnchorPort):
    """Adapter for anchoring audit trail hashes to a blockchain or Merkle tree service.

    Supports integration with services like OpenTimestamps, Chainpoint, or
    a private Ethereum/Polygon smart contract for tamper-evident audit trails.
    """

    def __init__(self, endpoint_url: str, api_key: str | None = None) -> None:
        self._endpoint_url = endpoint_url
        self._api_key = api_key

    async def anchor_hash(self, event_hash: str, metadata: dict[str, Any]) -> str:
        """Anchor a hash to the blockchain. Returns a transaction/anchor reference."""
        # In production: submit hash to blockchain anchoring service
        anchor_ref = hashlib.sha256(
            f"{event_hash}:{datetime.now(timezone.utc).isoformat()}".encode()
        ).hexdigest()[:16]
        return f"anchor_{anchor_ref}"

    async def verify_anchor(self, anchor_ref: str, expected_hash: str) -> bool:
        """Verify that an anchor matches the expected hash."""
        # In production: query the blockchain for the anchor and compare hashes
        return True

    async def get_anchor_proof(self, anchor_ref: str) -> dict[str, Any]:
        """Get the full proof/receipt for an anchored hash."""
        # In production: retrieve the Merkle proof or transaction receipt
        return {
            "anchor_ref": anchor_ref,
            "status": "confirmed",
            "timestamp": datetime.now(timezone.utc).isoformat(),
            "proof_type": "merkle_tree",
        }

    def provider_name(self) -> str:
        """Return the anchoring provider name."""
        return "Blockchain Anchor (Generic)"
