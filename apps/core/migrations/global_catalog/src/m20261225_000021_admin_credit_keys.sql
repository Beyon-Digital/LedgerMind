-- One row per idempotency key of an operator's credit change, on a person's
-- account or a firm's pool: a retry finds the first result instead of changing
-- the balance twice; the same key for anything else is refused.
CREATE TABLE IF NOT EXISTS global_catalog.admin_credit_keys (
    idempotency_key TEXT PRIMARY KEY CHECK (char_length(idempotency_key) BETWEEN 1 AND 200),
    account_kind TEXT NOT NULL CHECK (account_kind IN ('PERSON', 'FIRM')),
    account_id UUID NOT NULL,
    amount NUMERIC(20, 6) NOT NULL,
    entry_id UUID NOT NULL,
    created_by TEXT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
