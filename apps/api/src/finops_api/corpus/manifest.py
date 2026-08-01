"""Corpus manifest generation with a concrete Legacy baseline commit."""

from __future__ import annotations

import json
import re
import subprocess
from pathlib import Path
from typing import Any

from .fixtures import FIXTURE_NAMES, TENANTS

_SHA_PATTERN = re.compile(r"^[0-9a-f]{40}$")


def resolve_main_sha(repo_root: Path) -> str:
    """Resolve the local ``main`` ref to the exact commit used for capture."""

    completed = subprocess.run(
        ["git", "rev-parse", "--verify", "main^{commit}"],
        cwd=repo_root,
        capture_output=True,
        text=True,
        check=False,
    )
    sha = completed.stdout.strip().lower()
    if completed.returncode != 0 or not _SHA_PATTERN.fullmatch(sha):
        detail = completed.stderr.strip() or "main did not resolve to a commit"
        raise RuntimeError(f"cannot resolve Legacy capture baseline: {detail}")
    return sha


def build_manifest(legacy_commit_sha: str) -> dict[str, Any]:
    """Build the prerequisite manifest recorded before corpus capture."""

    sha = legacy_commit_sha.strip().lower()
    if not _SHA_PATTERN.fullmatch(sha):
        raise ValueError("legacy_commit_sha must be a concrete 40-character SHA")

    return {
        "schema_version": 1,
        "legacy_commit_sha": sha,
        "fixture_names": list(FIXTURE_NAMES),
        "provider_pins": {
            "COPILOT_LM_PROVIDER": "mock",
            "DOCUMENT_STORE_PROVIDER": "stub",
        },
        "capture_environment": {
            "dedicated_environment": "local_compose",
            "compose_file": "docker-compose.yml",
            "postgres_required": True,
            "redis_required": True,
            "tenant_schemas": [tenant.schema_name for tenant in TENANTS],
            "minimum_tenant_count": 2,
            "stub_url_shape": {
                "provider_shape": "azure_blob",
                "query_parameters": ["sp", "st", "se", "sig"],
                "permission": "r",
                "signature": "deterministic_hmac_sha256_fixed_test_key",
            },
        },
        "p12_scope": {
            "verifies": [
                "port wiring",
                "presigned URL assembly",
                "document ownership and denial paths",
            ],
            "does_not_verify": "live cloud integration",
            "live_provider_tests": "opt-in, credentialed, and skipped by default",
        },
    }


def write_manifest(path: Path, repo_root: Path) -> dict[str, Any]:
    """Resolve ``main`` now and atomically write the corpus manifest."""

    manifest = build_manifest(resolve_main_sha(repo_root))
    path.parent.mkdir(parents=True, exist_ok=True)
    temporary = path.with_suffix(f"{path.suffix}.tmp")
    temporary.write_text(
        json.dumps(manifest, indent=2, sort_keys=True) + "\n",
        encoding="utf-8",
    )
    temporary.replace(path)
    return manifest
