-- The credit ledger records which price a charge used.
--
-- `rate_cached_input` is the rate cached input tokens were charged at (NULL
-- when the price had none: they were charged as input tokens).
-- `cached_prompt_tokens` is the part of `prompt_tokens` charged at that rate.
-- `price_id` is the `ai_model_prices` row used; NULL means the provider row's
-- rates and multiplier were used.
--
-- Additive and re-runnable; existing rows read as "no cached tokens, provider
-- rates", which is what they were.

ALTER TABLE global_catalog.ai_credit_ledger
    ADD COLUMN IF NOT EXISTS rate_cached_input NUMERIC;
ALTER TABLE global_catalog.ai_credit_ledger
    ADD COLUMN IF NOT EXISTS cached_prompt_tokens BIGINT NOT NULL DEFAULT 0
        CHECK (cached_prompt_tokens >= 0);
ALTER TABLE global_catalog.ai_credit_ledger
    ADD COLUMN IF NOT EXISTS price_id UUID;
