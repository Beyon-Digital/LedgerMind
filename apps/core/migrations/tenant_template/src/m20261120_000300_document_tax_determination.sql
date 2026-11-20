-- Phase 5c (spec india-tax-determination), slice 1: schema and provenance
-- stamping. Additive: no existing row is updated and no guard function is
-- replaced. Issued rows stay frozen by the existing guards in
-- m20261002_000125, which are column-agnostic.

-- Line-tax rows already carried jurisdiction and registration columns, always
-- NULL; the jurisdiction column was two characters wide while
-- tax_codes.jurisdiction and tenant_tax_registrations.jurisdiction are 63.
-- Widening a VARCHAR and adding nullable columns without defaults rewrite
-- nothing and fire no row trigger.
ALTER TABLE commercial_line_taxes
    ALTER COLUMN jurisdiction TYPE VARCHAR(63),
    ADD COLUMN IF NOT EXISTS tax_code_id UUID,
    ADD COLUMN IF NOT EXISTS pack_id VARCHAR(63),
    ADD COLUMN IF NOT EXISTS pack_version VARCHAR(31),
    ADD COLUMN IF NOT EXISTS direction VARCHAR(7)
        CHECK (direction IS NULL OR direction IN ('OUTPUT', 'INPUT')),
    ADD COLUMN IF NOT EXISTS supply VARCHAR(15)
        CHECK (supply IS NULL OR supply IN
            ('domestic', 'intra_state', 'inter_state', 'export', 'unknown')),
    ADD COLUMN IF NOT EXISTS place_of_supply VARCHAR(63),
    ADD COLUMN IF NOT EXISTS hsn_sac VARCHAR(8),
    ADD COLUMN IF NOT EXISTS tax_category VARCHAR(31),
    ADD COLUMN IF NOT EXISTS tax_source VARCHAR(15)
        CHECK (tax_source IS NULL OR tax_source IN
            ('DETERMINED', 'OVERRIDE', 'MANUAL', 'ORIGINAL', 'NOT_DETERMINED')),
    ADD COLUMN IF NOT EXISTS book_tax_amount NUMERIC(28,4)
        CHECK (book_tax_amount IS NULL OR book_tax_amount >= 0),
    ADD COLUMN IF NOT EXISTS book_currency VARCHAR(3);
CREATE INDEX IF NOT EXISTS idx_line_taxes_registration
    ON commercial_line_taxes (registration_id, jurisdiction)
    WHERE registration_id IS NOT NULL;

-- Per-line determination record. A NULL tax_source marks a legacy line saved
-- before this migration (it issues exactly as before). Every existing row
-- satisfies the override-reason constraint because its tax_source is NULL.
ALTER TABLE commercial_lines_v2
    ADD COLUMN IF NOT EXISTS tax_source VARCHAR(15)
        CHECK (tax_source IS NULL OR tax_source IN
            ('DETERMINED', 'OVERRIDE', 'MANUAL', 'ORIGINAL',
             'NOT_TAXABLE', 'UNRESOLVED', 'NOT_DETERMINED')),
    ADD COLUMN IF NOT EXISTS determined_tax_code VARCHAR(31),
    ADD COLUMN IF NOT EXISTS tax_reason TEXT
        CHECK (tax_reason IS NULL OR char_length(tax_reason) BETWEEN 1 AND 500),
    ADD COLUMN IF NOT EXISTS tax_determination JSONB;
ALTER TABLE commercial_lines_v2
    DROP CONSTRAINT IF EXISTS commercial_lines_v2_override_reason;
ALTER TABLE commercial_lines_v2
    ADD CONSTRAINT commercial_lines_v2_override_reason
        CHECK (tax_source IS DISTINCT FROM 'OVERRIDE' OR tax_reason IS NOT NULL);
