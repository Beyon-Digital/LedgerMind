-- Super-user admin console: platform audit log, subscription plans/prices,
-- per-tenant subscriptions, and the AI provider registry (global catalog).
--
-- Every statement is re-runnable (IF NOT EXISTS / CREATE OR REPLACE) so a
-- partially applied revision can be replayed. Enum-like columns use CHECK
-- constraints instead of new PostgreSQL types to keep later changes cheap.
-- Money is NUMERIC(28,4) exactly like every other monetary column.

-- ---------------------------------------------------------------------------
-- admin_audit_log — append-only record of every platform-operator mutation.
-- Written in the SAME transaction as the mutation it describes; the payload
-- never carries secrets (the writer redacts credential-looking keys).
-- ---------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS global_catalog.admin_audit_log (
    id UUID PRIMARY KEY,
    actor_id TEXT NOT NULL,
    action TEXT NOT NULL,
    target_type TEXT NOT NULL,
    target_id TEXT NOT NULL,
    payload JSONB NOT NULL DEFAULT '{}'::jsonb,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
CREATE INDEX IF NOT EXISTS idx_admin_audit_log_created
    ON global_catalog.admin_audit_log (created_at DESC, id DESC);
CREATE INDEX IF NOT EXISTS idx_admin_audit_log_actor
    ON global_catalog.admin_audit_log (actor_id, created_at DESC);

CREATE OR REPLACE FUNCTION global_catalog.admin_audit_log_immutable()
RETURNS trigger AS $$
BEGIN
    RAISE EXCEPTION 'admin_audit_log is append-only';
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS admin_audit_log_no_update ON global_catalog.admin_audit_log;
CREATE TRIGGER admin_audit_log_no_update
    BEFORE UPDATE OR DELETE ON global_catalog.admin_audit_log
    FOR EACH ROW EXECUTE FUNCTION global_catalog.admin_audit_log_immutable();

-- ---------------------------------------------------------------------------
-- plans / plan_prices — the commercial catalogue.
-- ---------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS global_catalog.plans (
    id UUID PRIMARY KEY,
    code VARCHAR(63) NOT NULL UNIQUE
        CHECK (code ~ '^[a-z0-9][a-z0-9_-]{1,62}$'),
    name VARCHAR(120) NOT NULL CHECK (btrim(name) <> ''),
    description TEXT NOT NULL DEFAULT '',
    status VARCHAR(16) NOT NULL DEFAULT 'ACTIVE'
        CHECK (status IN ('ACTIVE', 'ARCHIVED')),
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE IF NOT EXISTS global_catalog.plan_prices (
    id UUID PRIMARY KEY,
    plan_id UUID NOT NULL REFERENCES global_catalog.plans (id),
    currency CHAR(3) NOT NULL CHECK (currency ~ '^[A-Z]{3}$'),
    billing_interval VARCHAR(8) NOT NULL
        CHECK (billing_interval IN ('MONTH', 'YEAR')),
    amount NUMERIC(28, 4) NOT NULL CHECK (amount > 0),
    status VARCHAR(16) NOT NULL DEFAULT 'ACTIVE'
        CHECK (status IN ('ACTIVE', 'ARCHIVED')),
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
CREATE INDEX IF NOT EXISTS idx_plan_prices_plan
    ON global_catalog.plan_prices (plan_id);
-- Prices are immutable; at most one ACTIVE price per (plan, currency, interval).
CREATE UNIQUE INDEX IF NOT EXISTS ux_plan_prices_active
    ON global_catalog.plan_prices (plan_id, currency, billing_interval)
    WHERE status = 'ACTIVE';

-- ---------------------------------------------------------------------------
-- tenant_subscriptions — commercial state only; no payment is processed here.
-- ---------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS global_catalog.tenant_subscriptions (
    id UUID PRIMARY KEY,
    tenant_id UUID NOT NULL REFERENCES global_catalog.tenants (id),
    plan_id UUID NOT NULL REFERENCES global_catalog.plans (id),
    price_id UUID NOT NULL REFERENCES global_catalog.plan_prices (id),
    status VARCHAR(16) NOT NULL
        CHECK (status IN ('TRIALING', 'ACTIVE', 'PAST_DUE', 'CANCELED')),
    trial_ends_at TIMESTAMPTZ,
    current_period_start TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    current_period_end TIMESTAMPTZ NOT NULL,
    cancel_at_period_end BOOLEAN NOT NULL DEFAULT FALSE,
    canceled_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
CREATE INDEX IF NOT EXISTS idx_tenant_subscriptions_created
    ON global_catalog.tenant_subscriptions (created_at DESC, id DESC);
CREATE INDEX IF NOT EXISTS idx_tenant_subscriptions_plan
    ON global_catalog.tenant_subscriptions (plan_id);
-- A tenant has exactly one live (non-canceled) subscription.
CREATE UNIQUE INDEX IF NOT EXISTS ux_tenant_subscriptions_live
    ON global_catalog.tenant_subscriptions (tenant_id)
    WHERE status <> 'CANCELED';

-- ---------------------------------------------------------------------------
-- ai_providers — platform-managed LM providers. API keys are stored only as
-- AES-256-GCM ciphertext (+ nonce) under ADMIN_SECRETS_KEY; the hint holds the
-- last four characters for operator recognition.
-- ---------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS global_catalog.ai_providers (
    id UUID PRIMARY KEY,
    code VARCHAR(63) NOT NULL UNIQUE
        CHECK (code ~ '^[a-z0-9][a-z0-9_-]{1,62}$'),
    kind VARCHAR(24) NOT NULL
        CHECK (kind IN ('azure_openai', 'openai', 'mock')),
    label VARCHAR(120) NOT NULL CHECK (btrim(label) <> ''),
    endpoint TEXT,
    deployment TEXT,
    api_version TEXT,
    model_ids TEXT[] NOT NULL DEFAULT '{}',
    enabled BOOLEAN NOT NULL DEFAULT TRUE,
    is_default BOOLEAN NOT NULL DEFAULT FALSE,
    secret_ciphertext BYTEA,
    secret_nonce BYTEA,
    secret_hint VARCHAR(8),
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CHECK ((secret_ciphertext IS NULL) = (secret_nonce IS NULL))
);
-- Exactly one default provider at a time.
CREATE UNIQUE INDEX IF NOT EXISTS ux_ai_providers_default
    ON global_catalog.ai_providers ((is_default)) WHERE is_default;
