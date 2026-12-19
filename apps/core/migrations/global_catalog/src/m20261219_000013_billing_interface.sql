-- Generic billing interface (unified workspaces): who may grant credits and set
-- entitlements, the per-account entitlements themselves, and the idempotency
-- keys of credit grants. Names no payment provider. Additive and re-runnable.

-- Registered machine callers of the billing interface. A token must carry the
-- scope `billing:write` AND its subject must be listed here and not revoked.
CREATE TABLE IF NOT EXISTS global_catalog.billing_principals (
    subject UUID PRIMARY KEY,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    revoked_at TIMESTAMPTZ
);

-- What an account is entitled to (for example `cloud_workspace`, `team`).
CREATE TABLE IF NOT EXISTS global_catalog.account_entitlements (
    account_id UUID NOT NULL,
    entitlement TEXT NOT NULL CHECK (char_length(entitlement) BETWEEN 1 AND 64),
    granted_by UUID NOT NULL,
    granted_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    expires_at TIMESTAMPTZ,
    PRIMARY KEY (account_id, entitlement)
);

-- One row per credit grant key: a retried grant finds its row instead of
-- crediting twice; the same key with another account or amount is refused.
CREATE TABLE IF NOT EXISTS global_catalog.credit_grant_keys (
    idempotency_key TEXT PRIMARY KEY CHECK (char_length(idempotency_key) BETWEEN 1 AND 200),
    account_id UUID NOT NULL,
    amount NUMERIC(20, 6) NOT NULL CHECK (amount > 0),
    granted_by UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
