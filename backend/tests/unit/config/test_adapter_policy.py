from __future__ import annotations

import pytest

from config.adapter_registry import (
    AdapterPolicyError,
    adapter_policy_violations,
    build_container,
    validate_adapter_policy,
    collect_adapter_capabilities,
    feature_runtime_violations,
)
from config.settings import get_settings


@pytest.fixture(autouse=True)
def _settings_cache_isolation():
    get_settings.cache_clear()
    yield
    get_settings.cache_clear()


@pytest.mark.parametrize('env_name', ['production', 'prod'])
def test_production_stub_adapters_are_blocked(monkeypatch: pytest.MonkeyPatch, env_name: str) -> None:
    monkeypatch.setenv('APP_ENV', env_name)
    monkeypatch.setenv('DATABASE_ADAPTER', 'sqlite')
    monkeypatch.setenv('EMAIL_ADAPTER', 'stub')
    monkeypatch.setenv('SMS_ADAPTER', 'stub')
    monkeypatch.setenv('PAYMENT_ADAPTER', 'stub')
    get_settings.cache_clear()

    settings = get_settings()
    capabilities = collect_adapter_capabilities(settings)
    with pytest.raises(AdapterPolicyError):
        validate_adapter_policy(settings, capabilities)


def test_non_production_allows_stub_adapters(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setenv('APP_ENV', 'development')
    monkeypatch.setenv('DATABASE_ADAPTER', 'sqlite')
    monkeypatch.setenv('EMAIL_ADAPTER', 'stub')
    monkeypatch.setenv('SMS_ADAPTER', 'stub')
    monkeypatch.setenv('PAYMENT_ADAPTER', 'stub')
    get_settings.cache_clear()

    settings = get_settings()
    capabilities = collect_adapter_capabilities(settings)
    validate_adapter_policy(settings, capabilities)

    assert capabilities['email'].is_stub is True
    assert capabilities['sms'].is_stub is True
    assert capabilities['payments'].is_stub is True


def test_policy_violations_include_actionable_hints(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setenv('APP_ENV', 'production')
    monkeypatch.setenv('EMAIL_ADAPTER', 'stub')
    monkeypatch.setenv('SMS_ADAPTER', 'stub')
    monkeypatch.setenv('PAYMENT_ADAPTER', 'stub')
    get_settings.cache_clear()

    settings = get_settings()
    capabilities = collect_adapter_capabilities(settings)
    violations = adapter_policy_violations(settings, capabilities)

    assert len(violations) >= 3
    assert any('EMAIL_ADAPTER=aws_ses' in msg for msg in violations)
    assert any('SMS_ADAPTER=aws_sms' in msg for msg in violations)
    assert any('PAYMENT_ADAPTER=razorpay' in msg for msg in violations)


def test_feature_runtime_violation_for_stub_digital_signing(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setenv('SIGNING_ADAPTER', 'stub')
    get_settings.cache_clear()

    settings = get_settings()
    capabilities = collect_adapter_capabilities(settings)
    violations = feature_runtime_violations('digital_signing', capabilities)

    assert len(violations) >= 1
    assert any('stub' in msg for msg in violations)
    assert any('digital_signing' in msg for msg in violations)


def test_feature_runtime_violation_reports_stub_only_mode(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setenv('PAYMENT_ADAPTER', 'stub')
    get_settings.cache_clear()

    settings = get_settings()
    capabilities = collect_adapter_capabilities(settings)
    violations = feature_runtime_violations('tax_filing', capabilities)

    assert any('only stub adapters are configured' in msg for msg in violations)
    assert any('payments' in msg for msg in violations)


def test_startup_container_fails_when_production_uses_stub_critical_modules(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setenv('APP_ENV', 'production')
    monkeypatch.setenv('EMAIL_ADAPTER', 'stub')
    monkeypatch.setenv('SMS_ADAPTER', 'stub')
    monkeypatch.setenv('PAYMENT_ADAPTER', 'stub')
    get_settings.cache_clear()

    with pytest.raises(AdapterPolicyError):
        build_container()
