from __future__ import annotations

from functools import lru_cache

from pydantic import Field
from pydantic_settings import BaseSettings, SettingsConfigDict


class Settings(BaseSettings):
    app_name: str = "LedgerMind"
    app_env: str = "development"

    @property
    def normalized_env(self) -> str:
        return self.app_env.strip().lower()

    @property
    def is_production(self) -> bool:
        return self.normalized_env in {"production", "prod"}

    @property
    def adapter_policy_enforce_no_stub_in_production(self) -> bool:
        return self.is_production and self.disallow_stub_adapters_in_production
    secret_key: str = "dev-secret-key"
    allowed_origins: list[str] = Field(
        default_factory=lambda: ["http://jae.local:3060"]
    )

    database_adapter: str = "postgresql"
    database_url: str = "postgresql+asyncpg://ledger:ledger@postgres:5432/ledgermind"
    database_admin_url: str = ""
    postgres_superuser: str = "postgres"
    postgres_superuser_password: str = ""

    jwt_secret: str = "change-me-to-a-random-secret-key-32"
    jwt_algorithm: str = "HS256"
    jwt_expiry_minutes: int = 60
    refresh_token_expiry_days: int = 30

    llm_adapter: str = "anthropic"
    anthropic_api_key: str = ""
    anthropic_model: str = "claude-sonnet-4-20250514"
    openai_api_key: str = ""
    openai_model: str = "gpt-4.1-mini"

    bank_adapter: str = "plaid"

    email_adapter: str = "auto"
    sms_adapter: str = "auto"
    payment_adapter: str = "auto"
    signing_adapter: str = "stub"
    disallow_stub_adapters_in_production: bool = True
    critical_stub_modules: str = "email,sms,payments"
    plaid_client_id: str = ""
    plaid_secret: str = ""
    plaid_env: str = "sandbox"

    # Ollama
    ollama_base_url: str = "http://localhost:11434"
    ollama_model: str = "llama3"

    # DSPy / AI feature flags
    dspy_enabled: bool = False
    ai_feature_flag: bool = False
    dspy_optimizer: str = "BootstrapFewShot"  # "BootstrapFewShot" | "MIPROv2" | "none"

    # Token quota limits per tier
    ai_quota_starter: int = 10_000
    ai_quota_growth: int = 100_000
    ai_quota_pro: int = 1_000_000

    default_tax_adapter: str = "australia_ato"
    redis_url: str = "redis://jae.local:6379/0"
    celery_broker_url: str = "redis://jae.local:6379/1"
    storage_adapter: str = "local"
    vite_hocuspocus_url: str = "ws://jae.local:1234"

    # Payments (Razorpay)
    razorpay_key_id: str = ""
    razorpay_key_secret: str = ""
    razorpay_webhook_secret: str = ""

    # AWS (SMS via End User Messaging + email via SES)
    aws_region: str = "us-east-1"
    aws_access_key_id: str = ""
    aws_secret_access_key: str = ""
    aws_sms_origination_number: str = ""  # E.164 phone number registered in End User Messaging
    aws_sms_sender_id: str = ""           # Alphanumeric sender ID (where supported)
    aws_ses_from_email: str = ""          # Verified SES sender address

    # Encryption
    encryption_key: str = ""

    # i18n
    default_locale: str = "en"
    supported_locales: str = "en,es,de,fr,hi,ar"

    model_config = SettingsConfigDict(
        env_file=".env", case_sensitive=False, extra="ignore"
    )


@lru_cache
def get_settings() -> Settings:
    return Settings()


settings = get_settings()
