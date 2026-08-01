"""Prepare the pinned Compose-backed Legacy corpus capture environment."""

from __future__ import annotations

import argparse
import asyncio
import os
from collections.abc import Mapping
from pathlib import Path

import asyncpg
import redis.asyncio as redis

from finops_api.db.config import build_registry, load_settings
from finops_api.db.identifiers import assert_safe_schema_name
from finops_api.db.migration_runner import upgrade_global_catalog

from .fixtures import CROSS_TENANT_BASELINE, FIXTURE_NAMES, apply_fixture
from .manifest import write_manifest

COPILOT_PROVIDER_ENV = "COPILOT_LM_PROVIDER"
DOCUMENT_PROVIDER_ENV = "DOCUMENT_STORE_PROVIDER"
CAPTURE_PROVIDER_PINS = {
    COPILOT_PROVIDER_ENV: "mock",
    DOCUMENT_PROVIDER_ENV: "stub",
}
CAPTURE_TARGETS = {
    "CAPTURE_ENVIRONMENT": "local_compose",
    "GLOBAL_CATALOG_HOST": "127.0.0.1",
    "GLOBAL_CATALOG_PORT": "55432",
    "GLOBAL_CATALOG_DB": "ledgermind_global_catalog",
    "TENANT_POOL_HOST": "127.0.0.1",
    "TENANT_POOL_PORT": "55432",
    "TENANT_POOL_DB": "ledgermind_tenant_pool",
    "REDIS_URL": "redis://127.0.0.1:56379/0",
}


def load_env_file(path: Path) -> None:
    """Load the authoritative capture env file over any ambient variables."""

    for line_number, raw_line in enumerate(
        path.read_text(encoding="utf-8").splitlines(), start=1
    ):
        line = raw_line.strip()
        if not line or line.startswith("#"):
            continue
        if "=" not in line:
            raise ValueError(f"{path}:{line_number}: expected KEY=VALUE")
        key, value = line.split("=", 1)
        key = key.strip()
        if not key:
            raise ValueError(f"{path}:{line_number}: environment key is empty")
        # The capture file is authoritative: ambient shell variables must not
        # redirect destructive fixture resets or replace either offline pin.
        os.environ[key] = value.strip()


def assert_capture_provider_pins(env: Mapping[str, str] | None = None) -> None:
    """Fail closed unless both offline providers are pinned for capture."""

    source = os.environ if env is None else env
    for variable, expected in CAPTURE_PROVIDER_PINS.items():
        actual = source.get(variable)
        if actual != expected:
            raise RuntimeError(
                f"capture requires {variable}={expected}; got {actual!r}"
            )


def assert_dedicated_capture_targets(env: Mapping[str, str] | None = None) -> None:
    """Refuse destructive resets unless every target is the local Compose stack."""

    source = os.environ if env is None else env
    for variable, expected in CAPTURE_TARGETS.items():
        actual = source.get(variable)
        if actual != expected:
            raise RuntimeError(
                f"capture target safety check requires {variable}={expected}; "
                f"got {actual!r}"
            )


async def _ensure_database(database: str) -> None:
    """Create one configured capture database if it does not already exist."""

    settings = load_settings("GLOBAL_CATALOG")
    safe_database = assert_safe_schema_name(database)
    admin_database = os.environ.get("CAPTURE_POSTGRES_ADMIN_DB", "postgres")
    connection = await asyncpg.connect(
        host=settings.host,
        port=settings.port,
        user=settings.user,
        password=settings.password,
        database=admin_database,
    )
    try:
        exists = await connection.fetchval(
            "SELECT 1 FROM pg_database WHERE datname = $1", safe_database
        )
        if not exists:
            await connection.execute(f'CREATE DATABASE "{safe_database}"')
    finally:
        await connection.close()


async def _ensure_capture_databases() -> None:
    """Create the independently addressable catalog and tenant-pool DBs."""

    catalog = load_settings("GLOBAL_CATALOG")
    tenant_pool = load_settings("TENANT_POOL")
    await _ensure_database(catalog.database)
    await _ensure_database(tenant_pool.database)


async def _reset_redis() -> None:
    """Require Redis to be reachable and reset the dedicated capture DB."""

    redis_url = os.environ.get("REDIS_URL", "redis://127.0.0.1:6379/0")
    client = redis.from_url(redis_url, decode_responses=True)
    try:
        if not await client.ping():
            raise RuntimeError("Redis did not answer PING")
        await client.flushdb()
    finally:
        await client.aclose()


async def prepare_capture_environment(
    *,
    fixture_name: str,
    repo_root: Path,
    manifest_path: Path,
    postgres_unix_socket: Path | None = None,
    redis_unix_socket: Path | None = None,
) -> dict[str, object]:
    """Migrate, provision two tenants, seed a fixture, and write the manifest.

    Unix-socket overrides exist solely for restricted sandboxes that cannot
    create a network namespace. The authoritative Compose targets are validated
    first, then both overrides remain local process-only transport substitutions.
    """

    assert_capture_provider_pins()
    assert_dedicated_capture_targets()
    if postgres_unix_socket is not None:
        socket_dir = postgres_unix_socket.resolve()
        if not socket_dir.is_dir():
            raise RuntimeError(f"PostgreSQL Unix socket directory is absent: {socket_dir}")
        os.environ["GLOBAL_CATALOG_HOST"] = str(socket_dir)
        os.environ["TENANT_POOL_HOST"] = str(socket_dir)
    if redis_unix_socket is not None:
        socket_path = redis_unix_socket.resolve()
        if not socket_path.exists():
            raise RuntimeError(f"Redis Unix socket is absent: {socket_path}")
        os.environ["REDIS_URL"] = f"unix://{socket_path}"

    await _ensure_capture_databases()
    registry = build_registry()
    try:
        await upgrade_global_catalog(registry.global_catalog_engine)
        await apply_fixture(fixture_name, registry)
        await _reset_redis()
        return write_manifest(manifest_path, repo_root)
    finally:
        await registry.dispose_all()


def _repo_root() -> Path:
    return Path(__file__).resolve().parents[5]


def main() -> None:
    """CLI entry point used after Compose reports PostgreSQL/Redis healthy."""

    repo_root = _repo_root()
    api_root = repo_root / "apps" / "api"
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--env-file",
        type=Path,
        default=api_root / ".env.capture",
        help="capture environment file (default: apps/api/.env.capture)",
    )
    parser.add_argument(
        "--fixture",
        choices=FIXTURE_NAMES,
        default=CROSS_TENANT_BASELINE,
        help="named database fixture to reconstruct",
    )
    parser.add_argument(
        "--manifest",
        type=Path,
        default=api_root / "corpus" / "manifest.json",
        help="corpus manifest destination",
    )
    args = parser.parse_args()

    load_env_file(args.env_file)
    manifest = asyncio.run(
        prepare_capture_environment(
            fixture_name=args.fixture,
            repo_root=repo_root,
            manifest_path=args.manifest,
        )
    )
    print(
        "Legacy capture environment ready: "
        f"fixture={args.fixture}, legacy_commit_sha={manifest['legacy_commit_sha']}"
    )


if __name__ == "__main__":
    main()
