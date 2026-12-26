-- What a customer document says about its sender and its buyer
-- (spec suite-docs-email-reports, 2.1 to 2.3). Everything here is append-only:
-- a correction is a new sender profile revision or a new document.
CREATE OR REPLACE FUNCTION documents_out_append_only() RETURNS trigger AS $$
BEGIN
    RAISE EXCEPTION 'append_only_violation:%', TG_TABLE_NAME;
END
$$ LANGUAGE plpgsql;

-- Logos by content, so a frozen document keeps the logo it was issued with.
CREATE TABLE IF NOT EXISTS sender_logos (
    entity_id   UUID NOT NULL REFERENCES legal_entity_profile (entity_id),
    sha256      CHAR(64) NOT NULL,
    mime_type   VARCHAR(16) NOT NULL,
    bytes       BYTEA NOT NULL,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (entity_id, sha256),
    CHECK (mime_type IN ('image/png', 'image/jpeg')),
    CHECK (octet_length(bytes) BETWEEN 1 AND 40960)
);

CREATE TABLE IF NOT EXISTS sender_profile_revisions (
    entity_id       UUID NOT NULL REFERENCES legal_entity_profile (entity_id),
    revision        INTEGER NOT NULL,
    profile         JSONB NOT NULL,
    logo_sha256     CHAR(64),
    created_command_id UUID NOT NULL UNIQUE,
    created_by_kind VARCHAR(24) NOT NULL,
    created_by_id   UUID NOT NULL,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (entity_id, revision),
    FOREIGN KEY (entity_id, logo_sha256) REFERENCES sender_logos (entity_id, sha256),
    CHECK (revision > 0),
    CHECK (jsonb_typeof(profile) = 'object')
);

-- One row per issued document, written once, beside the digest-checked snapshot.
CREATE TABLE IF NOT EXISTS commercial_document_presentation (
    header_id       UUID PRIMARY KEY REFERENCES commercial_headers_v2 (header_id),
    entity_id       UUID NOT NULL,
    capture_kind    VARCHAR(24) NOT NULL,
    facts           JSONB NOT NULL,
    facts_digest    CHAR(64) NOT NULL,
    created_command_id UUID,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CHECK (capture_kind IN ('AT_ISSUE', 'CAPTURED_AFTER_ISSUE')),
    CHECK (jsonb_typeof(facts) = 'object')
);

DO $$
DECLARE t text;
BEGIN
    FOREACH t IN ARRAY ARRAY['sender_logos', 'sender_profile_revisions',
                             'commercial_document_presentation'] LOOP
        EXECUTE format('DROP TRIGGER IF EXISTS %I ON %I', t || '_append_only', t);
        EXECUTE format('CREATE TRIGGER %I BEFORE UPDATE OR DELETE ON %I FOR EACH ROW '
                       'EXECUTE FUNCTION documents_out_append_only()', t || '_append_only', t);
        EXECUTE format('DROP TRIGGER IF EXISTS %I ON %I', t || '_no_truncate', t);
        EXECUTE format('CREATE TRIGGER %I BEFORE TRUNCATE ON %I FOR EACH STATEMENT '
                       'EXECUTE FUNCTION documents_out_append_only()', t || '_no_truncate', t);
    END LOOP;
END
$$;
