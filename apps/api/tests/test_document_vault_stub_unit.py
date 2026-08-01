"""Unit tests for the deterministic, Azure-shaped corpus StubStore."""

from __future__ import annotations

import uuid
from datetime import datetime, timedelta, timezone
from urllib.parse import parse_qs, urlparse

import pytest

from finops_api.vault.document_vault import (
    DOCUMENT_STORE_PROVIDER_ENV,
    DocumentRecord,
    VaultConfigurationError,
    _selected_document_store_provider,
    mint_stub_read_url,
)


def _record() -> DocumentRecord:
    return DocumentRecord(
        document_id=uuid.UUID("33333333-3333-4333-8333-333333333333"),
        blob_container="private-documents",
        blob_path="corpus_tenant_a/invoice.pdf",
    )


def test_stub_url_is_shape_faithful_read_only_and_exactly_fifteen_minutes() -> None:
    now = datetime(2025, 1, 15, 12, 0, tzinfo=timezone.utc)
    result = mint_stub_read_url(_record(), now=now)
    parsed = urlparse(result.authorized_url)
    query = parse_qs(parsed.query, strict_parsing=True)

    assert parsed.netloc == "stub.blob.core.windows.net"
    assert parsed.path == "/private-documents/corpus_tenant_a/invoice.pdf"
    assert set(query) == {"sp", "st", "se", "sig"}
    assert query["sp"] == ["r"]
    start = datetime.strptime(query["st"][0], "%Y-%m-%dT%H:%M:%SZ").replace(
        tzinfo=timezone.utc
    )
    expiry = datetime.strptime(query["se"][0], "%Y-%m-%dT%H:%M:%SZ").replace(
        tzinfo=timezone.utc
    )
    assert expiry - start == timedelta(minutes=15)
    assert result.expires_at == (now + timedelta(minutes=15)).isoformat()
    assert query["sig"][0]


def test_stub_signature_is_deterministic_and_bound_to_the_object() -> None:
    now = datetime(2025, 1, 15, 12, 0, tzinfo=timezone.utc)
    first = mint_stub_read_url(_record(), now=now)
    second = mint_stub_read_url(_record(), now=now)
    other = mint_stub_read_url(
        DocumentRecord(
            document_id=_record().document_id,
            blob_container=_record().blob_container,
            blob_path="corpus_tenant_a/other.pdf",
        ),
        now=now,
    )

    assert first.authorized_url == second.authorized_url
    assert parse_qs(urlparse(first.authorized_url).query)["sig"] != parse_qs(
        urlparse(other.authorized_url).query
    )["sig"]


def test_document_provider_selection_defaults_to_legacy_azure_and_rejects_unknown(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    monkeypatch.delenv(DOCUMENT_STORE_PROVIDER_ENV, raising=False)
    assert _selected_document_store_provider() == "azure_blob"

    monkeypatch.setenv(DOCUMENT_STORE_PROVIDER_ENV, "stub")
    assert _selected_document_store_provider() == "stub"

    monkeypatch.setenv(DOCUMENT_STORE_PROVIDER_ENV, "opaque")
    with pytest.raises(VaultConfigurationError, match="unsupported"):
        _selected_document_store_provider()
