-- Per-model prices with history. Effective-dated and append-only: a change
-- adds a row. The price in force for a model at an instant is the row with the
-- latest `effective_at` not after it (then the latest `created_at`, then the
-- greatest `id`). A model with no row in force costs what its provider row
-- says (`ai_providers.input_credits_per_1k`, `output_credits_per_1k`,
-- `credit_multiplier`), exactly as before this table existed.
--
-- Credits are an exact decimal, NUMERIC(20,6); never a float. A price is the
-- whole price: no multiplier applies to it. The optional `cost_*` columns hold
-- what the model costs the platform, in a named currency, for margin reports.
--
-- `model_ref` is `ai_models.id` with no foreign key, and the provider code and
-- model id are kept as text, so the history outlives a deleted provider.
--
-- Additive and re-runnable.

CREATE TABLE IF NOT EXISTS global_catalog.ai_model_prices (
    id UUID PRIMARY KEY,
    model_ref UUID NOT NULL,
    provider_code TEXT NOT NULL CHECK (length(provider_code) BETWEEN 1 AND 63),
    model_id TEXT NOT NULL CHECK (length(model_id) BETWEEN 1 AND 127),
    input_credits_per_1k NUMERIC(20, 6) NOT NULL
        CHECK (input_credits_per_1k > 0 AND input_credits_per_1k <= 1000000),
    output_credits_per_1k NUMERIC(20, 6) NOT NULL
        CHECK (output_credits_per_1k > 0 AND output_credits_per_1k <= 1000000),
    cached_input_credits_per_1k NUMERIC(20, 6)
        CHECK (cached_input_credits_per_1k IS NULL
               OR (cached_input_credits_per_1k > 0 AND cached_input_credits_per_1k <= 1000000)),
    cost_currency TEXT CHECK (cost_currency IS NULL OR cost_currency ~ '^[A-Z]{3}$'),
    cost_input_per_1k NUMERIC(20, 10)
        CHECK (cost_input_per_1k IS NULL OR cost_input_per_1k >= 0),
    cost_output_per_1k NUMERIC(20, 10)
        CHECK (cost_output_per_1k IS NULL OR cost_output_per_1k >= 0),
    cost_cached_input_per_1k NUMERIC(20, 10)
        CHECK (cost_cached_input_per_1k IS NULL OR cost_cached_input_per_1k >= 0),
    effective_at TIMESTAMPTZ NOT NULL,
    reason TEXT NOT NULL CHECK (length(btrim(reason)) BETWEEN 1 AND 500),
    set_by TEXT NOT NULL CHECK (length(set_by) BETWEEN 1 AND 200),
    confirmed_large_change BOOLEAN NOT NULL DEFAULT FALSE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    -- A price never takes effect before it was written.
    CONSTRAINT ck_ai_model_prices_not_backdated CHECK (effective_at >= created_at),
    -- A cost names its currency, and a currency comes with a cost.
    CONSTRAINT ck_ai_model_prices_cost_currency CHECK (
        (cost_currency IS NULL) = (cost_input_per_1k IS NULL
                                   AND cost_output_per_1k IS NULL
                                   AND cost_cached_input_per_1k IS NULL)
    )
);

CREATE INDEX IF NOT EXISTS idx_ai_model_prices_in_force
    ON global_catalog.ai_model_prices (model_ref, effective_at DESC, created_at DESC, id DESC);

CREATE OR REPLACE FUNCTION global_catalog.reject_ai_model_price_mutation()
RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN RAISE EXCEPTION 'ai_model_prices is append-only'; END; $$;
DROP TRIGGER IF EXISTS ai_model_prices_append_only ON global_catalog.ai_model_prices;
CREATE TRIGGER ai_model_prices_append_only
    BEFORE UPDATE OR DELETE ON global_catalog.ai_model_prices
    FOR EACH ROW EXECUTE FUNCTION global_catalog.reject_ai_model_price_mutation();
