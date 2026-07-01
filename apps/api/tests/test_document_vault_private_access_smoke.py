"""SMOKE test for the private-access-only contract of the Secure Document Vault.

This is a fast, network-free smoke check of the **application-side** invariant
behind Requirement 6.6: the backing document container is private-access-only,
so no blob is retrievable without a valid, unexpired ``SAS_Token``.

Provisioning the container as private-access-only is fundamentally an
infrastructure property (deferred to the persistence/infra layer per the spec's
Non-Goals), so there is no live Azure in the test environment. What this test
*can* assert — and does — is the contract the vault code upholds so that the
private-access-only container is never undermined from the application side:

* :func:`~finops_api.vault.document_vault.mint_read_sas` always routes through
  the ``sas_generator`` and always embeds the minted ``SAS_Token`` in the
  returned ``authorized_url`` — there is **no code path** that returns a
  public / unauthenticated blob URL.
* The minted permission is **read-only** and scoped to exactly the **single
  owning blob** (re-affirming least privilege; no write/delete/list).
* The vault module configures **no public-container / public-access** setting
  anywhere in its source — a source-level check that the module never weakens
  the container's private-access-only posture.

The Azure dependencies are faked exactly as in the SAS property test
(``test_document_vault_sas_property.py``): a spy ``sas_generator`` captures its
kwargs and returns a sentinel token, and a fake ``blob_service_client`` returns
a sentinel user-delegation key. No real Azure call is made.

_Validates: Requirement 6.6_
"""

from __future__ import annotations

import re
import uuid
from datetime import datetime, timezone
from pathlib import Path
from typing import Any

import finops_api.vault.document_vault as vault_module
from finops_api.graphql_schema import SecureUrlResult
from finops_api.vault.document_vault import (
    DocumentRecord,
    VaultSettings,
    mint_read_sas,
)


class _FakeBlobServiceClient:
    """A faked ``BlobServiceClient`` returning a sentinel user-delegation key."""

    def __init__(self) -> None:
        self.sentinel_key = object()

    def get_user_delegation_key(
        self, *, key_start_time: datetime, key_expiry_time: datetime
    ) -> Any:
        return self.sentinel_key


class _SpySasGenerator:
    """A faked ``generate_blob_sas`` recording its kwargs and returning a token."""

    def __init__(self) -> None:
        self.captured: dict[str, Any] | None = None
        self.call_count = 0

    def __call__(self, **kwargs: Any) -> str:
        self.call_count += 1
        self.captured = dict(kwargs)
        return "sv=fake&sig=token"


def _make_settings() -> VaultSettings:
    """Settings with no account key so the user-delegation path is exercised."""
    return VaultSettings(
        account_name="acct",
        account_url="https://acct.blob.core.windows.net",
        account_key=None,
    )


def _make_record() -> DocumentRecord:
    return DocumentRecord(
        document_id=uuid.uuid4(),
        blob_container="private-docs",
        blob_path="tenant/abc/invoice.pdf",
    )


def test_minting_always_routes_through_sas_generator_and_embeds_token() -> None:
    """No public URL path: the authorized URL always embeds a minted SAS token.

    The vault only ever issues access via the ``sas_generator``; the returned
    ``authorized_url`` carries the SAS token as its query string, so a caller
    can never receive a bare, unauthenticated blob URL (Requirement 6.6).
    """
    record = _make_record()
    settings_ = _make_settings()
    fake_client = _FakeBlobServiceClient()
    spy_generator = _SpySasGenerator()

    result = mint_read_sas(
        record,
        now=datetime(2025, 1, 1, tzinfo=timezone.utc),
        settings=settings_,
        blob_service_client=fake_client,
        sas_generator=spy_generator,
    )

    # The SAS generator was invoked — access is *always* mediated by a SAS.
    assert spy_generator.call_count == 1
    assert spy_generator.captured is not None

    # The returned URL embeds the minted token; it is never a public URL.
    assert isinstance(result, SecureUrlResult)
    assert "?sv=fake&sig=token" in result.authorized_url
    assert result.authorized_url.endswith("?sv=fake&sig=token")
    # The token is present as the query string — the URL is not retrievable bare.
    base, _, query = result.authorized_url.partition("?")
    assert query == "sv=fake&sig=token"
    assert base == (
        f"{settings_.account_url}/{record.blob_container}/{record.blob_path}"
    )


def test_minted_permission_is_read_only_single_blob() -> None:
    """The SAS is least-privilege: read-only and scoped to exactly one blob.

    Re-affirms that the private-access-only container is only ever opened by a
    read-only, single-blob SAS — never a broader or mutating grant (Req 6.6).
    """
    record = _make_record()
    fake_client = _FakeBlobServiceClient()
    spy_generator = _SpySasGenerator()

    mint_read_sas(
        record,
        now=datetime(2025, 1, 1, tzinfo=timezone.utc),
        settings=_make_settings(),
        blob_service_client=fake_client,
        sas_generator=spy_generator,
    )

    assert spy_generator.captured is not None
    captured = spy_generator.captured

    # Read-only: read granted, all mutating/listing rights off. The canonical
    # read-only Azure SAS permission string is exactly "r".
    permission = captured["permission"]
    assert getattr(permission, "read") is True
    # Every mutating/listing right must be off (absent attributes default off).
    for attr in ("write", "delete", "add", "create", "list", "tag", "update"):
        assert getattr(permission, attr, False) is False
    # The canonical read-only Azure SAS permission string is exactly "r".
    assert str(permission) == "r"

    # Scoped to exactly the single owning blob — not the container, not another.
    assert captured["container_name"] == record.blob_container
    assert captured["blob_name"] == record.blob_path


def test_vault_module_configures_no_public_access() -> None:
    """Source-level check: the vault never configures public container access.

    The private-access-only posture must not be weakened from the application
    side, so the module sets no ``public_access`` / public-container option
    anywhere in its source (Requirement 6.6).
    """
    source = Path(vault_module.__file__).read_text(encoding="utf-8")

    # No public-access configuration knobs appear as code in the module.
    forbidden_patterns = (
        r"public_access",
        r"PublicAccess",
        r"set_container_access_policy",
        r"BlobPublicAccess",
        r"allow_blob_public_access",
    )
    for pattern in forbidden_patterns:
        assert re.search(pattern, source) is None, (
            f"vault module must not configure public access; found {pattern!r}"
        )

    # The module's only blob permission is the read-only SAS permission.
    assert "BlobSasPermissions(read=True)" in source
