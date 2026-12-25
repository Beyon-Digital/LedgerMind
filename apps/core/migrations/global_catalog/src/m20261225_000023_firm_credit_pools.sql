-- A firm's shared balance of AI credits, which its people draw on for client
-- work. People outside a firm, and work outside a client, keep the personal
-- account (`ai_credit_accounts`). Credits are an exact decimal, never money.
CREATE TABLE IF NOT EXISTS global_catalog.firm_credit_pools (
    firm_id UUID PRIMARY KEY REFERENCES global_catalog.firms (id),
    balance NUMERIC(20, 6) NOT NULL DEFAULT 0,
    -- The most the firm may use in a calendar month (UTC); NULL is no limit.
    monthly_limit NUMERIC(20, 6) CHECK (monthly_limit IS NULL OR monthly_limit >= 0),
    -- Below this the pool is shown as low; NULL never is.
    low_balance_at NUMERIC(20, 6) CHECK (low_balance_at IS NULL OR low_balance_at >= 0),
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
-- Which pool paid; NULL is the person's own account. `user_id` is always the
-- person who made the call (the nil id on an operator's pool adjustment).
ALTER TABLE global_catalog.ai_credit_ledger
    ADD COLUMN IF NOT EXISTS pool_firm_id UUID;
CREATE INDEX IF NOT EXISTS idx_ai_credit_ledger_pool
    ON global_catalog.ai_credit_ledger (pool_firm_id, created_at DESC, entry_id DESC)
    WHERE pool_firm_id IS NOT NULL;
