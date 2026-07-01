"""SMOKE test for the realtime/vault client imports in ``apps/api``.

This is a fast, network-free smoke check that the foundational toolchain added
by the API GraphQL and Realtime spec is present and correctly wired:

* ``redis.asyncio``, ``azure.storage.blob``, and ``azure.identity`` import
  cleanly inside the ``apps/api`` environment and expose the symbols this spec
  depends on — the ``redis.asyncio`` pub/sub client for cross-instance fan-out
  (Requirement 11.1) and the Azure Blob SAS / AAD-credential abstractions for
  the Secure Document Vault (Requirement 6.3).
* The three new packages scaffolded for this spec — ``finops_api.graphql``,
  ``finops_api.vault``, and ``finops_api.realtime`` — are importable, confirming
  the package layout the resolvers, vault, and hub will live in is present
  (Requirements 6.3, 11.1).

No live database, no Redis broker, and no Azure endpoint are required: a bare
``import`` opens no socket, constructs no client, and contacts no external
service — which is precisely the point of this smoke test.

_Validates: Requirements 6.3, 11.1_
"""

from __future__ import annotations

import importlib


def test_redis_asyncio_imports_cleanly() -> None:
    """``redis.asyncio`` imports in apps/api and exposes its pub/sub client (Req 11.1)."""
    import redis
    import redis.asyncio as redis_asyncio

    # The import resolved to a real, versioned module.
    assert redis.__version__
    # The async client used for the redis.asyncio pub/sub fan-out is present.
    assert hasattr(redis_asyncio, "Redis")
    assert callable(redis_asyncio.Redis)
    # ``from_url`` is the constructor the RedisFanout adapter will use; importing
    # it makes no connection (the client connects lazily on first command).
    assert hasattr(redis_asyncio.Redis, "from_url")


def test_azure_storage_blob_imports_cleanly() -> None:
    """``azure.storage.blob`` imports and exposes the SAS abstractions (Req 6.3)."""
    import azure.storage.blob as blob

    # The single-blob SAS the Document_Vault mints is built from these symbols.
    assert hasattr(blob, "BlobServiceClient")
    assert hasattr(blob, "BlobSasPermissions")
    assert hasattr(blob, "generate_blob_sas")
    assert callable(blob.generate_blob_sas)
    # Read-only permission must be constructible without any I/O.
    read_only = blob.BlobSasPermissions(read=True)
    assert read_only.read is True


def test_azure_identity_imports_cleanly() -> None:
    """``azure.identity`` imports and exposes the AAD credential (Req 6.3)."""
    import azure.identity as identity

    # The user-delegation-key (AAD) SAS path prefers DefaultAzureCredential;
    # the class is present and constructing it opens no network connection.
    assert hasattr(identity, "DefaultAzureCredential")
    assert callable(identity.DefaultAzureCredential)


def test_new_finops_api_packages_are_importable() -> None:
    """The graphql/vault/realtime packages import cleanly (Req 6.3, 11.1)."""
    for package_name in (
        "finops_api.graphql",
        "finops_api.vault",
        "finops_api.realtime",
    ):
        module = importlib.import_module(package_name)
        # Each resolved to a real package (a package exposes ``__path__``).
        assert module is not None
        assert hasattr(module, "__path__"), f"{package_name} is not a package"
