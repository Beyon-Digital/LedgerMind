-- One row per credit reversal key: a retried reversal finds its row instead of
-- removing credits twice; the same key with another account or amount is refused.
-- `removed` is what was actually taken (never more than the balance held).
CREATE TABLE IF NOT EXISTS global_catalog.credit_reversal_keys (
    idempotency_key TEXT PRIMARY KEY CHECK (char_length(idempotency_key) BETWEEN 1 AND 200),
    account_id UUID NOT NULL,
    requested NUMERIC(20, 6) NOT NULL CHECK (requested > 0),
    removed NUMERIC(20, 6) NOT NULL DEFAULT 0 CHECK (removed >= 0),
    reversed_by UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
