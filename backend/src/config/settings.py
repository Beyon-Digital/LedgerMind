from __future__ import annotations

from functools import lru_cache

from pydantic import Field
from pydantic_settings import BaseSettings, SettingsConfigDict


class Settings(BaseSettings):
    app_name: str = "LedgerMind"
    app_env: str = "development"
    secret_key: str = "dev-secret-key"
    allowed_origins: list[str] = Field(
        default_factory=lambda: ["http://localhost:3060"]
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
    plaid_client_id: str = ""
    plaid_secret: str = ""
    plaid_env: str = "sandbox"

    default_tax_adapter: str = "australia_ato"
    redis_url: str = "redis://localhost:6379/0"
    celery_broker_url: str = "redis://localhost:6379/1"
    storage_adapter: str = "local"
    vite_hocuspocus_url: str = "ws://localhost:1234"

    model_config = SettingsConfigDict(
        env_file=".env", case_sensitive=False, extra="ignore"
    )


@lru_cache
def get_settings() -> Settings:
    return Settings()


settings = get_settings()
