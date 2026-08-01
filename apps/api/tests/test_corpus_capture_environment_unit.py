"""Unit coverage for the pinned Legacy corpus capture prerequisites."""

from __future__ import annotations

import json
import os
import re
from pathlib import Path

import pytest

from finops_api.corpus.environment import (
    assert_capture_provider_pins,
    assert_dedicated_capture_targets,
    load_env_file,
)
from finops_api.corpus.fixtures import (
    COPILOT_WORKFLOWS,
    CROSS_TENANT_BASELINE,
    EMPTY_TWO_TENANTS,
    FIXTURE_NAMES,
    TENANTS,
    fixture_named,
)
from finops_api.corpus.manifest import build_manifest, resolve_main_sha, write_manifest


def _repo_root() -> Path:
    return Path(__file__).resolve().parents[3]


def test_capture_fixture_registry_is_named_stable_and_cross_tenant() -> None:
    assert FIXTURE_NAMES == (
        EMPTY_TWO_TENANTS,
        CROSS_TENANT_BASELINE,
        COPILOT_WORKFLOWS,
    )
    assert len(TENANTS) >= 2
    assert len({tenant.tenant_id for tenant in TENANTS}) == len(TENANTS)
    assert len({tenant.schema_name for tenant in TENANTS}) == len(TENANTS)
    assert fixture_named(CROSS_TENANT_BASELINE) == CROSS_TENANT_BASELINE


def test_unknown_fixture_is_rejected_with_available_names() -> None:
    with pytest.raises(ValueError) as raised:
        fixture_named("missing")
    for name in FIXTURE_NAMES:
        assert name in str(raised.value)


def test_capture_provider_pins_fail_closed() -> None:
    assert_capture_provider_pins(
        {
            "COPILOT_LM_PROVIDER": "mock",
            "DOCUMENT_STORE_PROVIDER": "stub",
        }
    )
    with pytest.raises(RuntimeError, match="COPILOT_LM_PROVIDER=mock"):
        assert_capture_provider_pins(
            {
                "COPILOT_LM_PROVIDER": "azure_openai",
                "DOCUMENT_STORE_PROVIDER": "stub",
            }
        )
    with pytest.raises(RuntimeError, match="DOCUMENT_STORE_PROVIDER=stub"):
        assert_capture_provider_pins({"COPILOT_LM_PROVIDER": "mock"})


def test_manifest_records_concrete_sha_fixtures_pins_and_p12_limit() -> None:
    sha = "a" * 40
    manifest = build_manifest(sha)

    assert manifest["legacy_commit_sha"] == sha
    assert manifest["fixture_names"] == list(FIXTURE_NAMES)
    assert manifest["provider_pins"] == {
        "COPILOT_LM_PROVIDER": "mock",
        "DOCUMENT_STORE_PROVIDER": "stub",
    }
    assert manifest["capture_environment"]["minimum_tenant_count"] == 2
    assert manifest["capture_environment"]["stub_url_shape"] == {
        "provider_shape": "azure_blob",
        "query_parameters": ["sp", "st", "se", "sig"],
        "permission": "r",
        "signature": "deterministic_hmac_sha256_fixed_test_key",
    }
    assert manifest["p12_scope"]["does_not_verify"] == "live cloud integration"


@pytest.mark.parametrize("bad_sha", ["main", "abc123", "g" * 40, "a" * 39])
def test_manifest_rejects_a_moving_or_malformed_baseline(bad_sha: str) -> None:
    with pytest.raises(ValueError, match="concrete 40-character SHA"):
        build_manifest(bad_sha)


def test_write_manifest_resolves_local_main_at_write_time(tmp_path: Path) -> None:
    repo_root = _repo_root()
    expected_sha = resolve_main_sha(repo_root)
    output = tmp_path / "manifest.json"

    manifest = write_manifest(output, repo_root)
    persisted = json.loads(output.read_text(encoding="utf-8"))

    assert re.fullmatch(r"[0-9a-f]{40}", expected_sha)
    assert manifest["legacy_commit_sha"] == expected_sha
    assert persisted == manifest



def test_capture_env_file_overrides_ambient_values(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    env_file = tmp_path / ".env.capture"
    env_file.write_text(
        "COPILOT_LM_PROVIDER=mock\nDOCUMENT_STORE_PROVIDER=stub\n",
        encoding="utf-8",
    )
    monkeypatch.setenv("COPILOT_LM_PROVIDER", "azure_openai")
    monkeypatch.setenv("DOCUMENT_STORE_PROVIDER", "azure_blob")

    load_env_file(env_file)

    assert os.environ["COPILOT_LM_PROVIDER"] == "mock"
    assert os.environ["DOCUMENT_STORE_PROVIDER"] == "stub"


def test_destructive_capture_targets_are_locked_to_local_compose() -> None:
    safe = {
        "CAPTURE_ENVIRONMENT": "local_compose",
        "GLOBAL_CATALOG_HOST": "127.0.0.1",
        "GLOBAL_CATALOG_PORT": "55432",
        "GLOBAL_CATALOG_DB": "ledgermind_global_catalog",
        "TENANT_POOL_HOST": "127.0.0.1",
        "TENANT_POOL_PORT": "55432",
        "TENANT_POOL_DB": "ledgermind_tenant_pool",
        "REDIS_URL": "redis://127.0.0.1:56379/0",
    }
    assert_dedicated_capture_targets(safe)

    redirected = dict(safe, GLOBAL_CATALOG_HOST="catalog.example.invalid")
    with pytest.raises(RuntimeError, match="target safety check"):
        assert_dedicated_capture_targets(redirected)
