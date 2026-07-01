"""Fast property test for least-privilege, short-lived SAS issuance.

# Feature: api-graphql-and-realtime, Property 9: SAS is least-privilege and short-lived

This is a fast, in-process property test (Hypothesis, >=100 iterations; no real
Azure calls) covering the design's **Property 9**. For any owned document and
any issue time ``now``, :func:`finops_api.vault.document_vault.mint_read_sas`
mints a SAS that grants **read-only** permission to exactly the single owning
blob (no write/delete/list, no other blob), expiring at ``now + 15 minutes``
with a validity window no greater than fifteen minutes.

The Azure dependencies are faked: an injected ``sas_generator`` captures the
keyword arguments it is called with (permission, container/blob names, expiry,
start, the delegation key) and returns a sentinel token string, and an injected
``blob_service_client`` exposes ``get_user_delegation_key`` returning a sentinel
(capturing the requested key window). ``VaultSettings.account_key`` is left
``None`` so the preferred user-delegation path is exercised with no real Azure
call.

**Validates: Requirements 6.3, 6.4, 6.5**
"""

from __future__ import annotations

import uuid
from datetime import datetime, timedelta, timezone
from typing import Any

from hypothesis import given, settings
from hypothesis import strategies as st

from finops_api.graphql_schema import SecureUrlResult
from finops_api.vault.document_vault import (
    SAS_TTL,
    DocumentRecord,
    VaultSettings,
    mint_read_sas,
)

# >=100 iterations as required by the property; deadline disabled because
# Hypothesis shrinking over the datetime/string domain can occasionally exceed
# the default per-example deadline even though each example is cheap.
_PBT_SETTINGS = settings(max_examples=200, deadline=None)

#: Exactly fifteen minutes - the SAS validity window the property pins.
_FIFTEEN_MINUTES = timedelta(minutes=15)


class _FakeBlobServiceClient:
    """A faked ``BlobServiceClient`` whose delegation key is a sentinel.

    Captures the ``key_start_time``/``key_expiry_time`` it is asked for so the
    test can confirm the delegation window matches the SAS window, and returns
    a unique sentinel object standing in for the real user-delegation key.
    """

    def __init__(self) -> None:
        self.requested_start: Any = None
        self.requested_expiry: Any = None
        self.sentinel_key = object()

    def get_user_delegation_key(
        self, *, key_start_time: datetime, key_expiry_time: datetime
    ) -> Any:
        self.requested_start = key_start_time
        self.requested_expiry = key_expiry_time
        return self.sentinel_key


class _CapturingSasGenerator:
    """A faked ``generate_blob_sas`` that records its kwargs and returns a token."""

    def __init__(self) -> None:
        self.captured: dict[str, Any] | None = None

    def __call__(self, **kwargs: Any) -> str:
        self.captured = dict(kwargs)
        return "sv=fake&sig=token"


# A non-empty printable string suitable for container/path names (no slashes
# at the boundaries that would distort the assembled URL comparison).
_names = st.text(
    alphabet=st.characters(
        min_codepoint=33, max_codepoint=126, blacklist_characters="/?#"
    ),
    min_size=1,
    max_size=40,
)


@st.composite
def document_records(draw: st.DrawFn) -> DocumentRecord:
    """Draw a :class:`DocumentRecord` with a uuid4 id and non-empty names."""
    return DocumentRecord(
        document_id=uuid.uuid4(),
        blob_container=draw(_names),
        blob_path=draw(_names),
    )


# Timezone-aware issue times spanning a wide range; the impl computes
# ``now + 15 minutes`` so any aware datetime is a valid issue time.
_issue_times = st.datetimes(
    min_value=datetime(1, 1, 2),
    max_value=datetime(9998, 12, 31),
    timezones=st.just(timezone.utc),
)


def _is_read_only(permission: Any) -> bool:
    """True iff a ``BlobSasPermissions`` grants read and nothing else."""
    # Read must be granted; every other known mutating/listing right must be off.
    if not getattr(permission, "read", False):
        return False
    forbidden = (
        "write",
        "delete",
        "delete_previous_version",
        "add",
        "create",
        "list",
        "tag",
        "move",
        "execute",
        "set_immutability_policy",
        "permanent_delete",
        "update",
        "process",
        "filter_by_tags",
    )
    for attr in forbidden:
        if getattr(permission, attr, False):
            return False
    return True


# --------------------------------------------------------------------------- #
# Property 9 - mint_read_sas is least-privilege (read-only, single owning blob)
#              and short-lived (expiry = now + 15 min, window <= 15 min).
# --------------------------------------------------------------------------- #
@_PBT_SETTINGS
@given(record=document_records(), now=_issue_times)
def test_mint_read_sas_is_least_privilege_and_short_lived(
    record: DocumentRecord, now: datetime
) -> None:
    """∀ owned document, issue time: read-only, single blob, 15-minute SAS.

    **Validates: Requirements 6.3, 6.4, 6.5**
    """
    settings_ = VaultSettings(
        account_name="acct",
        account_url="https://acct.blob.core.windows.net",
        account_key=None,
    )
    fake_client = _FakeBlobServiceClient()
    capturing_generator = _CapturingSasGenerator()

    result = mint_read_sas(
        record,
        now=now,
        settings=settings_,
        blob_service_client=fake_client,
        sas_generator=capturing_generator,
    )

    assert capturing_generator.captured is not None
    captured = capturing_generator.captured

    # --- Least privilege: read-only permission (Req 6.5) -------------------- #
    permission = captured["permission"]
    assert _is_read_only(permission), f"permission must be read-only, got {permission!r}"
    assert getattr(permission, "read") is True
    assert getattr(permission, "write") is False
    assert getattr(permission, "delete") is False
    # Canonical read-only SAS permission string is exactly "r".
    assert str(permission) == "r"

    # --- Least privilege: exactly the single owning blob (Req 6.5) ---------- #
    assert captured["container_name"] == record.blob_container
    assert captured["blob_name"] == record.blob_path

    # --- Short-lived: expiry = now + 15 min, window <= 15 min (Req 6.3, 6.4) - #
    expected_expiry = now + _FIFTEEN_MINUTES
    assert SAS_TTL == _FIFTEEN_MINUTES
    assert captured["expiry"] == expected_expiry
    assert captured["start"] == now
    window = captured["expiry"] - captured["start"]
    assert window <= _FIFTEEN_MINUTES
    assert window == _FIFTEEN_MINUTES

    # User-delegation path: the delegation key sentinel is threaded through and
    # its requested window matches the SAS window; no account key is used.
    assert captured["user_delegation_key"] is fake_client.sentinel_key
    assert captured["account_key"] is None
    assert fake_client.requested_start == now
    assert fake_client.requested_expiry == expected_expiry

    # --- Returned result reflects the same single blob and expiry ----------- #
    assert isinstance(result, SecureUrlResult)
    assert result.document_id == str(record.document_id)
    assert result.expires_at == expected_expiry.isoformat()
    assert result.authorized_url == (
        f"{settings_.account_url}/{record.blob_container}/{record.blob_path}"
        "?sv=fake&sig=token"
    )
    # The authorized URL embeds the single owning blob and the minted token.
    assert record.blob_container in result.authorized_url
    assert record.blob_path in result.authorized_url
    assert "sv=fake&sig=token" in result.authorized_url
