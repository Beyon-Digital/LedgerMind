-- How a GST registration is taxed from a date: the regular scheme, or the
-- composition scheme with its category (spec india-tax-depth, requirement 6.1).
-- The scheme on a date is the latest row in force by then; no row is regular.
CREATE TABLE IF NOT EXISTS tax_registration_schemes (
    event_id             UUID PRIMARY KEY,
    registration_id      UUID NOT NULL REFERENCES tenant_tax_registrations (id),
    seq                  INTEGER NOT NULL,
    scheme               VARCHAR(12) NOT NULL,
    composition_category VARCHAR(16),
    effective_from       DATE NOT NULL,
    command_id           UUID NOT NULL UNIQUE,
    recorded_by_kind     VARCHAR(24) NOT NULL,
    recorded_by_id       UUID NOT NULL,
    created_at           TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (registration_id, seq),
    CHECK (seq > 0),
    CHECK (scheme IN ('REGULAR', 'COMPOSITION')),
    CHECK (composition_category IS NULL OR composition_category IN
        ('MANUFACTURER', 'TRADER', 'RESTAURANT', 'SERVICES')),
    CHECK ((scheme = 'COMPOSITION') = (composition_category IS NOT NULL))
);
CREATE INDEX IF NOT EXISTS idx_tax_registration_schemes_effective
    ON tax_registration_schemes (registration_id, effective_from DESC, seq DESC);
DROP TRIGGER IF EXISTS tax_registration_schemes_append_only ON tax_registration_schemes;
CREATE TRIGGER tax_registration_schemes_append_only
    BEFORE UPDATE OR DELETE ON tax_registration_schemes
    FOR EACH ROW EXECUTE FUNCTION india_tax_append_only();
