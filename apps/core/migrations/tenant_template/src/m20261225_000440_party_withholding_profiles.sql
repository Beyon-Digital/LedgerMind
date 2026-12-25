-- What a party's withholding depends on beyond its PAN (spec india-tax-depth,
-- requirement 7.5): the kind of payee when a person states it, the section its
-- bills usually fall under, and its lower-deduction certificates. Whole
-- revisions, never edited.
CREATE TABLE IF NOT EXISTS party_withholding_profiles (
    profile_id             UUID PRIMARY KEY,
    entity_id              UUID NOT NULL,
    party_id               UUID NOT NULL REFERENCES parties (party_id),
    revision               INTEGER NOT NULL,
    deductee_kind_override VARCHAR(16),
    default_section        VARCHAR(31),
    certificates           JSONB NOT NULL DEFAULT '[]',
    command_id             UUID NOT NULL UNIQUE,
    recorded_by_kind       VARCHAR(24) NOT NULL,
    recorded_by_id         UUID NOT NULL,
    created_at             TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (party_id, revision),
    CHECK (revision > 0),
    CHECK (deductee_kind_override IS NULL
           OR deductee_kind_override IN ('INDIVIDUAL_HUF', 'OTHER'))
);
DROP TRIGGER IF EXISTS party_withholding_profiles_append_only ON party_withholding_profiles;
CREATE TRIGGER party_withholding_profiles_append_only
    BEFORE UPDATE OR DELETE ON party_withholding_profiles
    FOR EACH ROW EXECUTE FUNCTION india_tax_append_only();
