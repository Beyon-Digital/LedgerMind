CREATE TABLE IF NOT EXISTS tax_profile_revisions (
    entity_id UUID NOT NULL REFERENCES legal_entity_profile(entity_id),
    version INTEGER NOT NULL CHECK (version > 0),
    snapshot JSONB NOT NULL CHECK (jsonb_typeof(snapshot) = 'object'),
    snapshot_digest VARCHAR(64) NOT NULL CHECK (snapshot_digest ~ '^[a-f0-9]{64}$'),
    created_by UUID NOT NULL,
    command_id UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (entity_id, version),
    UNIQUE (command_id)
);

CREATE OR REPLACE FUNCTION reject_tax_profile_revision_mutation()
RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    RAISE EXCEPTION 'tax_profile_revisions are append-only';
END;
$$;

DROP TRIGGER IF EXISTS tax_profile_revisions_append_only ON tax_profile_revisions;
CREATE TRIGGER tax_profile_revisions_append_only
    BEFORE UPDATE OR DELETE ON tax_profile_revisions
    FOR EACH ROW EXECUTE FUNCTION reject_tax_profile_revision_mutation();

DROP TRIGGER IF EXISTS tax_profile_revisions_no_truncate ON tax_profile_revisions;
CREATE TRIGGER tax_profile_revisions_no_truncate
    BEFORE TRUNCATE ON tax_profile_revisions
    FOR EACH STATEMENT EXECUTE FUNCTION reject_tax_profile_revision_mutation();
