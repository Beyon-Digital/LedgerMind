-- When reminders are sent on their own (spec suite-docs-email-reports, 4.1).
-- A new workspace has no policy, and a saved one does nothing until a person
-- turns it on.
CREATE TABLE IF NOT EXISTS dunning_policy_revisions (
    entity_id       UUID NOT NULL REFERENCES legal_entity_profile (entity_id),
    revision        INTEGER NOT NULL,
    policy          JSONB NOT NULL,
    created_command_id UUID NOT NULL UNIQUE,
    created_by_kind VARCHAR(24) NOT NULL,
    created_by_id   UUID NOT NULL,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (entity_id, revision),
    CHECK (revision > 0),
    CHECK (jsonb_typeof(policy) = 'object')
);
CREATE TABLE IF NOT EXISTS dunning_policy_activations (
    seq             BIGSERIAL PRIMARY KEY,
    entity_id       UUID NOT NULL REFERENCES legal_entity_profile (entity_id),
    active          BOOLEAN NOT NULL,
    command_id      UUID NOT NULL UNIQUE,
    created_by_kind VARCHAR(24) NOT NULL,
    created_by_id   UUID NOT NULL,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
CREATE INDEX IF NOT EXISTS idx_dunning_policy_activations_entity
    ON dunning_policy_activations (entity_id, seq DESC);

DO $$
DECLARE t text;
BEGIN
    FOREACH t IN ARRAY ARRAY['dunning_policy_revisions', 'dunning_policy_activations'] LOOP
        EXECUTE format('DROP TRIGGER IF EXISTS %I ON %I', t || '_append_only', t);
        EXECUTE format('CREATE TRIGGER %I BEFORE UPDATE OR DELETE ON %I FOR EACH ROW '
                       'EXECUTE FUNCTION documents_out_append_only()', t || '_append_only', t);
        EXECUTE format('DROP TRIGGER IF EXISTS %I ON %I', t || '_no_truncate', t);
        EXECUTE format('CREATE TRIGGER %I BEFORE TRUNCATE ON %I FOR EACH STATEMENT '
                       'EXECUTE FUNCTION documents_out_append_only()', t || '_no_truncate', t);
    END LOOP;
END
$$;
