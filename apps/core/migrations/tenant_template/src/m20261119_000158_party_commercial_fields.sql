-- Party commercial fields (roadmap Phase 4, spec party-item-data req 2.1).
-- A credit limit (exact, never a float), a default currency and the tax
-- treatment the party is registered under. All nullable and additive: existing
-- parties and posted documents are untouched; Phase 5c reads `tax_treatment`
-- for determination, this phase only stores it.
ALTER TABLE parties
    ADD COLUMN IF NOT EXISTS credit_limit NUMERIC(28,4)
        CHECK (credit_limit IS NULL OR credit_limit >= 0),
    ADD COLUMN IF NOT EXISTS default_currency VARCHAR(3)
        CHECK (default_currency IS NULL OR default_currency ~ '^[A-Z]{3}$'),
    ADD COLUMN IF NOT EXISTS tax_treatment VARCHAR(15)
        CHECK (tax_treatment IS NULL OR tax_treatment IN
            ('REGISTERED', 'UNREGISTERED', 'COMPOSITION', 'SEZ', 'OVERSEAS'));
