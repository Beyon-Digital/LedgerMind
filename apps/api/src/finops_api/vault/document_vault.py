"""Secure Document Vault — per-tenant ownership and short-lived SAS issuance.

This module backs the ``getPrivateDocumentUrl`` perimeter operation (PRD §3.1,
Requirement 6). It performs two things and nothing below them:

1. **Per-tenant ownership** — :func:`lookup_document` reads the assumed
   read-only ``Document_Registry`` (the ``tenant_documents`` table) through
   spec-1's :func:`~finops_api.db.connection_resolver.resolve_connection`. The
   connection is tenant-scoped, so a row for the requested ``document_id``
   exists *iff* the requesting tenant owns it. A ``document_id`` owned by
   another tenant is simply invisible on that connection and yields ``None``
   (cross-tenant denial with no separate tenant-id filter to forget —
   Requirements 6.1, 6.7).

2. **Least-privilege, short-lived SAS** — :func:`mint_read_sas` builds a SAS
   granting **read-only** access (`BlobSasPermissions(read=True)` only — no
   write/delete/list) to exactly the single owning blob, expiring ``now + 15
   minutes`` (Requirements 6.3, 6.4, 6.5). A **user-delegation-key** (AAD) SAS
   is preferred over an account-key SAS. :func:`resolve_private_document_url`
   composes the two: it raises an ``Authorization_Error`` (a
   :class:`graphql.GraphQLError` with ``code = "FORBIDDEN"``) — issuing no SAS
   or URL — when ownership fails, and otherwise returns a populated
   :class:`~finops_api.graphql_schema.SecureUrlResult` (Requirement 6.2).

Authentication, the BOLA tenant boundary, and the RBAC ``ledger:read`` scope
check are enforced by the field guards (``TenantContextRequired`` +
``ScopeRequired``) *before* these functions run, so they assume an
already-authorized :class:`~finops_api.auth.TenantContext`.

**Chosen signatures.** Because both DB-touching functions need to open a
tenant-scoped connection, they accept the spec-1 ``EngineRegistry`` and the
``Global_Catalog`` :class:`~sqlalchemy.ext.asyncio.AsyncEngine` explicitly as
their first two parameters (the same pair :func:`resolve_connection` requires):

* ``lookup_document(registry, catalog, ctx, document_id) -> DocumentRecord | None``
* ``resolve_private_document_url(registry, catalog, ctx, document_id, *, ...)``
* ``mint_read_sas(record, *, now, ...)`` is pure-ish: it takes the issue time
  and injectable Azure dependencies (a ``BlobServiceClient`` for the
  user-delegation key, a :class:`VaultSettings`, and the SAS generator), so a
  faked blob/user-delegation client can drive it with no real Azure calls.

All Azure account/endpoint configuration is read from the environment (never
hardcoded), mirroring the env-var pattern in :mod:`finops_api.db.config`.
"""

from __future__ import annotations

import base64
import hashlib
import hmac
import os
import uuid
from dataclasses import dataclass, field
from datetime import datetime, timedelta, timezone
from typing import Any, Callable, Optional
from urllib.parse import urlencode

import strawberry
from azure.storage.blob import BlobSasPermissions, generate_blob_sas
from graphql import GraphQLError
from sqlalchemy import Column, MetaData, Table, Text, select, text
from sqlalchemy.dialects import postgresql as pg
from sqlalchemy.ext.asyncio import AsyncEngine

from ..auth import TenantContext
from ..db.config import EngineRegistry
from ..db.connection_resolver import resolve_connection
from ..graphql_schema import SecureUrlResult

__all__ = [
    "DocumentRecord",
    "VaultSettings",
    "VaultConfigurationError",
    "SAS_TTL",
    "AZURE_STORAGE_ACCOUNT_NAME_ENV",
    "AZURE_STORAGE_ACCOUNT_URL_ENV",
    "AZURE_STORAGE_ACCOUNT_KEY_ENV",
    "DOCUMENT_STORE_PROVIDER_ENV",
    "PROVIDER_AZURE_BLOB",
    "PROVIDER_STUB",
    "tenant_documents",
    "load_vault_settings",
    "lookup_document",
    "mint_read_sas",
    "mint_stub_read_url",
    "resolve_private_document_url",
]

#: The SAS validity window: exactly fifteen minutes from issue (Req 6.3, 6.4).
SAS_TTL = timedelta(minutes=15)

#: Environment variables configuring the backing private blob account. Read at
#: issue time (never hardcoded), mirroring :mod:`finops_api.db.config`.
AZURE_STORAGE_ACCOUNT_NAME_ENV = "AZURE_STORAGE_ACCOUNT_NAME"
AZURE_STORAGE_ACCOUNT_URL_ENV = "AZURE_STORAGE_ACCOUNT_URL"
AZURE_STORAGE_ACCOUNT_KEY_ENV = "AZURE_STORAGE_ACCOUNT_KEY"

#: Provider pin used by corpus capture. Absence preserves the Legacy Azure path.
DOCUMENT_STORE_PROVIDER_ENV = "DOCUMENT_STORE_PROVIDER"
PROVIDER_AZURE_BLOB = "azure_blob"
PROVIDER_STUB = "stub"

#: Public test material: deterministic by design and never used by a live store.
_STUB_ACCOUNT_URL = "https://stub.blob.core.windows.net"
_STUB_SIGNING_KEY = b"ledgermind-corpus-stub-signing-key-v1"


# --------------------------------------------------------------------------- #
# Document_Registry — assumed read-only table (physical DDL owned by spec 1)
# --------------------------------------------------------------------------- #
#
# Defined against a local, schema-less ``MetaData`` so that ``resolve_connection``'s
# ``schema_translate_map = {None: <tenant_schema>}`` resolves the unqualified
# ``tenant_documents`` name into the requesting tenant's own schema — mirroring
# the per-tenant template pattern in :mod:`finops_api.db.tables`
# (``tenant_metadata``). This spec only *reads* this table; it creates nothing.
_vault_metadata = MetaData()  # schema is bound at query time via schema_translate_map

tenant_documents = Table(
    "tenant_documents",
    _vault_metadata,
    Column("document_id", pg.UUID(as_uuid=True), primary_key=True),
    Column("blob_container", Text, nullable=False),
    Column("blob_path", Text, nullable=False),
    Column(
        "created_at",
        pg.TIMESTAMP(timezone=True),
        nullable=False,
        server_default=text("NOW()"),
    ),
)


class VaultConfigurationError(RuntimeError):
    """Raised when required Azure blob account configuration is absent.

    Surfaced as a server misconfiguration (not a client authorization failure)
    so the missing variable can be diagnosed without leaking it to the caller.
    """


@dataclass(frozen=True)
class DocumentRecord:
    """A single owned document's location in private blob storage.

    A record exists for the requesting tenant *iff* a matching ``tenant_documents``
    row is visible on that tenant's scoped connection; its presence is the
    ownership proof (Requirement 6.1).

    Attributes:
        document_id: The registry primary key identifying the document.
        blob_container: The container holding the single owning blob.
        blob_path: The path of the single owning blob within the container.
    """

    document_id: uuid.UUID
    blob_container: str
    blob_path: str


@dataclass(frozen=True)
class VaultSettings:
    """Immutable Azure blob account configuration for SAS issuance.

    Loaded from the environment by :func:`load_vault_settings`; the
    ``account_key`` (when present) is never logged. A user-delegation-key (AAD)
    SAS is preferred; the account key is a fall-back only.

    Attributes:
        account_name: The storage account name (used to sign the SAS).
        account_url: The blob endpoint base, e.g.
            ``https://<account>.blob.core.windows.net`` (no trailing slash).
        account_key: The optional shared account key for the fall-back
            account-key SAS path; ``None`` when only AAD is configured.
    """

    account_name: str
    account_url: str
    account_key: Optional[str] = field(default=None, repr=False)


def load_vault_settings() -> VaultSettings:
    """Load the blob account configuration from the environment, fail-fast.

    Reads :data:`AZURE_STORAGE_ACCOUNT_NAME_ENV` (required),
    :data:`AZURE_STORAGE_ACCOUNT_URL_ENV` (optional — defaults to
    ``https://<account>.blob.core.windows.net``), and
    :data:`AZURE_STORAGE_ACCOUNT_KEY_ENV` (optional — only used for the
    account-key fall-back). No connection literal appears in source.

    Returns:
        A frozen :class:`VaultSettings`.

    Raises:
        VaultConfigurationError: If the account name is missing or empty.
    """
    account_name = (os.environ.get(AZURE_STORAGE_ACCOUNT_NAME_ENV) or "").strip()
    if not account_name:
        raise VaultConfigurationError(
            f"{AZURE_STORAGE_ACCOUNT_NAME_ENV} is not configured"
        )

    account_url = (os.environ.get(AZURE_STORAGE_ACCOUNT_URL_ENV) or "").strip()
    if not account_url:
        account_url = f"https://{account_name}.blob.core.windows.net"

    account_key = (os.environ.get(AZURE_STORAGE_ACCOUNT_KEY_ENV) or "").strip() or None

    return VaultSettings(
        account_name=account_name,
        account_url=account_url.rstrip("/"),
        account_key=account_key,
    )


def _coerce_document_id(document_id: object) -> uuid.UUID | None:
    """Return ``document_id`` as a :class:`uuid.UUID`, or ``None`` if not one.

    The registry ``document_id`` column is a UUID; a malformed/non-UUID value
    can match no row, so it is treated exactly like an absent document
    (→ ``None`` → denial) rather than raising.
    """
    if isinstance(document_id, uuid.UUID):
        return document_id
    if isinstance(document_id, str):
        try:
            return uuid.UUID(document_id)
        except ValueError:
            return None
    return None


async def lookup_document(
    registry: EngineRegistry,
    catalog: AsyncEngine,
    ctx: TenantContext,
    document_id: object,
) -> DocumentRecord | None:
    """Resolve a document's blob location iff the requesting tenant owns it.

    Opens a tenant-scoped connection via
    :func:`~finops_api.db.connection_resolver.resolve_connection` and selects the
    ``tenant_documents`` row for ``document_id``. Because the connection is
    tenant-scoped, the unqualified table name resolves only into the requesting
    tenant's schema, so a row exists *iff* the document is owned by that tenant
    (Requirement 6.1). A ``document_id`` owned by another tenant — or absent
    entirely, or not a valid UUID — yields ``None`` (Requirement 6.7).

    Args:
        registry: The spec-1 engine registry supplying the pool/silo engines.
        catalog: The ``Global_Catalog`` engine used to resolve the tenant route.
        ctx: The authenticated, BOLA/RBAC-authorized tenant context.
        document_id: The requested document identifier (UUID or UUID string).

    Returns:
        A :class:`DocumentRecord` when a matching row exists in the tenant's own
        scope, otherwise ``None``.
    """
    doc_uuid = _coerce_document_id(document_id)
    if doc_uuid is None:
        return None

    query = select(
        tenant_documents.c.document_id,
        tenant_documents.c.blob_container,
        tenant_documents.c.blob_path,
    ).where(tenant_documents.c.document_id == doc_uuid)

    async with resolve_connection(registry, catalog, ctx) as connection:
        result = await connection.execute(query)
        row = result.one_or_none()

    if row is None:
        return None

    return DocumentRecord(
        document_id=row.document_id,
        blob_container=row.blob_container,
        blob_path=row.blob_path,
    )


def _build_blob_service_client(settings: VaultSettings) -> Any:
    """Construct an AAD-authenticated ``BlobServiceClient`` for delegation keys.

    Imported lazily so the module (and the account-key / faked-client paths)
    never force an :mod:`azure.identity` credential to be constructed. Used only
    on the production user-delegation path.

    Args:
        settings: The resolved vault settings carrying the account endpoint.

    Returns:
        A ``BlobServiceClient`` bound to the blob endpoint with a
        ``DefaultAzureCredential``.
    """
    from azure.identity import DefaultAzureCredential
    from azure.storage.blob import BlobServiceClient

    credential = DefaultAzureCredential()
    return BlobServiceClient(account_url=settings.account_url, credential=credential)


def mint_read_sas(
    record: DocumentRecord,
    *,
    now: datetime,
    settings: VaultSettings | None = None,
    blob_service_client: Any | None = None,
    sas_generator: Callable[..., str] = generate_blob_sas,
) -> SecureUrlResult:
    """Mint a least-privilege, short-lived read-only SAS for one owning blob.

    Builds a SAS granting **read-only** access (``BlobSasPermissions(read=True)``
    — no write/delete/list permission) scoped to exactly the single owning blob
    (``record.blob_container`` + ``record.blob_path``), with ``expiry = now +
    15 minutes`` (Requirements 6.3, 6.4, 6.5). A **user-delegation-key** (AAD)
    SAS is preferred over an account-key SAS: a delegation key is obtained from
    the supplied (or AAD-constructed) ``BlobServiceClient`` whenever one is
    available, and the account key is used only as a fall-back when no
    delegation client can be obtained.

    The Azure dependencies are injectable so a faked blob/user-delegation client
    and SAS generator can drive this function with no real Azure calls.

    Args:
        record: The owned document's blob location.
        now: The issue time; the SAS starts at ``now`` and expires at
            ``now + 15 minutes``.
        settings: The vault settings; loaded from the environment when ``None``.
        blob_service_client: An optional client used to obtain the
            user-delegation key (preferred SAS path); when ``None`` and no
            account key is configured, an AAD client is constructed.
        sas_generator: The SAS-building callable (defaults to
            :func:`azure.storage.blob.generate_blob_sas`); injectable for tests.

    Returns:
        A :class:`SecureUrlResult` with the ``document_id``, an ``authorized_url``
        embedding the SAS, and ``expires_at = (now + 15 minutes)`` as an ISO
        timestamp string.

    Raises:
        VaultConfigurationError: If neither a user-delegation client nor an
            account key is available to sign the SAS.
    """
    settings = settings or load_vault_settings()
    expiry = now + SAS_TTL

    # Read-only, single-blob permission — never write/delete/list (Req 6.5).
    permission = BlobSasPermissions(read=True)

    user_delegation_key: Any | None = None
    account_key: str | None = None

    # Prefer a user-delegation-key (AAD) SAS. Use the injected client when given;
    # otherwise build an AAD client when no account key is configured. Fall back
    # to the account key only when no delegation client is available (Req 6.3).
    client = blob_service_client
    if client is None and settings.account_key is None:
        client = _build_blob_service_client(settings)

    if client is not None:
        user_delegation_key = client.get_user_delegation_key(
            key_start_time=now,
            key_expiry_time=expiry,
        )
    elif settings.account_key is not None:
        account_key = settings.account_key
    else:
        raise VaultConfigurationError(
            "No user-delegation client or account key available to sign the SAS"
        )

    sas_token = sas_generator(
        account_name=settings.account_name,
        container_name=record.blob_container,
        blob_name=record.blob_path,
        permission=permission,
        expiry=expiry,
        start=now,
        account_key=account_key,
        user_delegation_key=user_delegation_key,
    )

    authorized_url = (
        f"{settings.account_url}/{record.blob_container}/{record.blob_path}"
        f"?{sas_token}"
    )

    return SecureUrlResult(
        document_id=strawberry.ID(str(record.document_id)),
        authorized_url=authorized_url,
        expires_at=expiry.isoformat(),
    )


def mint_stub_read_url(record: DocumentRecord, *, now: datetime) -> SecureUrlResult:
    """Mint a deterministic, Azure-shaped read URL without a network call.

    The stub intentionally emits exactly ``sp``, ``st``, ``se``, and ``sig``.
    Its signature is HMAC-SHA256 over the same stable request fields using a
    fixed public test key. This is not a cloud credential or an Azure signature;
    it exists so corpus capture exercises permission/window/signature parsing
    instead of passing the SAS comparator vacuously with an opaque URL.
    """

    start = now.astimezone(timezone.utc)
    expiry = start + SAS_TTL
    start_text = start.strftime("%Y-%m-%dT%H:%M:%SZ")
    expiry_text = expiry.strftime("%Y-%m-%dT%H:%M:%SZ")
    permission = "r"
    string_to_sign = "\n".join(
        (
            permission,
            start_text,
            expiry_text,
            record.blob_container,
            record.blob_path,
        )
    )
    signature = base64.b64encode(
        hmac.new(
            _STUB_SIGNING_KEY,
            string_to_sign.encode("utf-8"),
            hashlib.sha256,
        ).digest()
    ).decode("ascii")
    query = urlencode(
        {
            "sp": permission,
            "st": start_text,
            "se": expiry_text,
            "sig": signature,
        }
    )
    authorized_url = (
        f"{_STUB_ACCOUNT_URL}/{record.blob_container}/{record.blob_path}?{query}"
    )
    return SecureUrlResult(
        document_id=strawberry.ID(str(record.document_id)),
        authorized_url=authorized_url,
        expires_at=expiry.isoformat(),
    )


def _selected_document_store_provider() -> str:
    """Return the selected Legacy capture adapter, rejecting unknown values."""

    provider = os.environ.get(DOCUMENT_STORE_PROVIDER_ENV, PROVIDER_AZURE_BLOB)
    provider = provider.strip()
    if provider not in {PROVIDER_AZURE_BLOB, PROVIDER_STUB}:
        raise VaultConfigurationError(
            f"unsupported {DOCUMENT_STORE_PROVIDER_ENV} value: {provider!r}"
        )
    return provider


def _authorization_error() -> GraphQLError:
    """Build the ``Authorization_Error`` returned when ownership fails.

    A :class:`graphql.GraphQLError` carrying ``code = "FORBIDDEN"``, matching the
    perimeter's existing error convention (see
    :class:`~finops_api.graphql_schema.TenantContextRequired`). Raising it issues
    no SAS and no URL (Requirement 6.2).
    """
    return GraphQLError(
        "Authorization failure: the requested document is not owned by this tenant",
        extensions={"code": "FORBIDDEN"},
    )


async def resolve_private_document_url(
    registry: EngineRegistry,
    catalog: AsyncEngine,
    ctx: TenantContext,
    document_id: object,
    *,
    now: datetime | None = None,
    settings: VaultSettings | None = None,
    blob_service_client: Any | None = None,
    sas_generator: Callable[..., str] = generate_blob_sas,
) -> SecureUrlResult:
    """Resolve a short-lived authorized URL for an owned private document.

    Verifies ownership via :func:`lookup_document`; when the document is not
    owned by the requesting tenant (``None``), raises an ``Authorization_Error``
    and issues **no** SAS or URL (Requirement 6.2). Otherwise mints a
    read-only, single-blob, 15-minute SAS via :func:`mint_read_sas` and returns
    the populated :class:`SecureUrlResult` (Requirement 6.3).

    Args:
        registry: The spec-1 engine registry.
        catalog: The ``Global_Catalog`` engine.
        ctx: The authenticated, BOLA/RBAC-authorized tenant context.
        document_id: The requested document identifier (UUID or UUID string).
        now: The issue time; defaults to the current UTC time when ``None``.
        settings: The vault settings; loaded from the environment when ``None``.
        blob_service_client: Optional injected client for the user-delegation
            SAS path (preferred).
        sas_generator: Injectable SAS-building callable (defaults to the Azure
            SDK's ``generate_blob_sas``).

    Returns:
        A :class:`SecureUrlResult` for the owned document.

    Raises:
        GraphQLError: ``FORBIDDEN`` when the document is not owned by the
            requesting tenant; no SAS or URL is issued.
    """
    record = await lookup_document(registry, catalog, ctx, document_id)
    if record is None:
        raise _authorization_error()

    issue_time = now if now is not None else datetime.now(timezone.utc)
    provider = _selected_document_store_provider()
    if provider == PROVIDER_STUB:
        return mint_stub_read_url(record, now=issue_time)

    return mint_read_sas(
        record,
        now=issue_time,
        settings=settings,
        blob_service_client=blob_service_client,
        sas_generator=sas_generator,
    )
