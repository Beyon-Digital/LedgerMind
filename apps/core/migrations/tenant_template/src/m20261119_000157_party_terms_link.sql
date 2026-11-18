-- Party default payment terms (roadmap Phase 4, spec party-item-data, req 1.4).
-- A party may reference one `payment_terms` row of its entity as the default
-- for new documents. Nullable and additive: existing parties and posted
-- documents are untouched, and the terms a document used stay on the document.
ALTER TABLE parties
    ADD COLUMN IF NOT EXISTS default_payment_terms_id UUID
        REFERENCES payment_terms (payment_terms_id);
CREATE INDEX IF NOT EXISTS idx_parties_default_terms
    ON parties (default_payment_terms_id)
    WHERE default_payment_terms_id IS NOT NULL;
