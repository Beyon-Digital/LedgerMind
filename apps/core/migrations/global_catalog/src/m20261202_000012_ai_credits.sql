-- Managed AI credits: per-provider pricing, one balance per user account, and
-- an append-only ledger of every grant and every metered model call.
--
-- Unit: "credits" (exact decimal, NUMERIC(20,6); never a float). A run costs
--   (prompt_tokens/1000 * input_credits_per_1k
--    + completion_tokens/1000 * output_credits_per_1k) * credit_multiplier
-- rounded once to six places. A provider with no rates configured costs 0 and
-- its ledger rows carry priced = FALSE.
--
-- Additive and re-runnable (IF NOT EXISTS / guarded constraints), so the frozen
-- golden schema fixtures stay a strict subset.

ALTER TABLE global_catalog.ai_providers
    ADD COLUMN IF NOT EXISTS input_credits_per_1k NUMERIC(20, 6);
ALTER TABLE global_catalog.ai_providers
    ADD COLUMN IF NOT EXISTS output_credits_per_1k NUMERIC(20, 6);
ALTER TABLE global_catalog.ai_providers
    ADD COLUMN IF NOT EXISTS credit_multiplier NUMERIC(10, 4) NOT NULL DEFAULT 1;

DO $$
BEGIN
    IF NOT EXISTS (
        SELECT 1 FROM pg_constraint
        WHERE conname = 'ck_ai_providers_credit_rates'
          AND conrelid = 'global_catalog.ai_providers'::regclass
    ) THEN
        ALTER TABLE global_catalog.ai_providers
            ADD CONSTRAINT ck_ai_providers_credit_rates
            CHECK (
                (input_credits_per_1k IS NULL
                    OR (input_credits_per_1k >= 0 AND input_credits_per_1k <= 1000000))
                AND (output_credits_per_1k IS NULL
                    OR (output_credits_per_1k >= 0 AND output_credits_per_1k <= 1000000))
                AND credit_multiplier > 0
                AND credit_multiplier <= 1000
            );
    END IF;
END
$$;

-- One balance per user account (across workspaces). Created lazily with a
-- SIGNUP grant by the first metered action; there is no foreign key so a
-- deleted user keeps an auditable ledger.
CREATE TABLE IF NOT EXISTS global_catalog.ai_credit_accounts (
    user_id UUID PRIMARY KEY,
    balance NUMERIC(20, 6) NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

-- Append-only ledger. `amount` is signed (a debit is negative) and
-- `balance_after` is the account balance once the row was applied.
-- `run_id` is the run a charge belongs to; for a metered call that has no run
-- (suggestions, evals, document extraction) it holds a deterministic key
-- derived from a stable id, so a retried call is charged once.
-- `provider_id` is the admin console's provider code (what a run records).
-- The nil user id (all zeros) marks an unattributed call: it never touches an
-- account and is always priced = FALSE.
CREATE TABLE IF NOT EXISTS global_catalog.ai_credit_ledger (
    entry_id UUID PRIMARY KEY,
    user_id UUID NOT NULL,
    tenant_id UUID,
    entry_kind TEXT NOT NULL
        CHECK (entry_kind IN ('GRANT', 'DEBIT', 'REFUND', 'ADJUST', 'SIGNUP')),
    amount NUMERIC(20, 6) NOT NULL,
    balance_after NUMERIC(20, 6) NOT NULL,
    run_id UUID,
    conversation_id UUID,
    purpose TEXT CHECK (purpose IS NULL OR length(purpose) <= 32),
    provider_id TEXT CHECK (provider_id IS NULL OR length(provider_id) <= 63),
    model_id TEXT CHECK (model_id IS NULL OR length(model_id) <= 127),
    prompt_tokens BIGINT NOT NULL DEFAULT 0 CHECK (prompt_tokens >= 0),
    completion_tokens BIGINT NOT NULL DEFAULT 0 CHECK (completion_tokens >= 0),
    rate_input NUMERIC,
    rate_output NUMERIC,
    multiplier NUMERIC,
    priced BOOLEAN NOT NULL DEFAULT TRUE,
    memo TEXT CHECK (memo IS NULL OR length(memo) <= 500),
    created_by TEXT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CHECK (
        (entry_kind = 'DEBIT' AND amount <= 0)
        OR (entry_kind IN ('GRANT', 'SIGNUP', 'REFUND') AND amount >= 0)
        OR entry_kind = 'ADJUST'
    )
);

-- A settled run is debited exactly once: a retried settle finds this row.
CREATE UNIQUE INDEX IF NOT EXISTS ux_ai_credit_ledger_run_debit
    ON global_catalog.ai_credit_ledger (run_id, entry_kind)
    WHERE run_id IS NOT NULL AND entry_kind = 'DEBIT';
CREATE INDEX IF NOT EXISTS idx_ai_credit_ledger_user_created
    ON global_catalog.ai_credit_ledger (user_id, created_at DESC, entry_id DESC);
CREATE INDEX IF NOT EXISTS idx_ai_credit_ledger_run
    ON global_catalog.ai_credit_ledger (run_id)
    WHERE run_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_ai_credit_ledger_created
    ON global_catalog.ai_credit_ledger (created_at DESC);

CREATE OR REPLACE FUNCTION global_catalog.reject_ai_credit_ledger_mutation()
RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN RAISE EXCEPTION 'ai_credit_ledger is append-only'; END; $$;
DROP TRIGGER IF EXISTS ai_credit_ledger_append_only ON global_catalog.ai_credit_ledger;
CREATE TRIGGER ai_credit_ledger_append_only
    BEFORE UPDATE OR DELETE ON global_catalog.ai_credit_ledger
    FOR EACH ROW EXECUTE FUNCTION global_catalog.reject_ai_credit_ledger_mutation();
