-- Links a customer opens without signing in (spec suite-docs-email-reports, 14).
-- The token itself is never stored: only its hash.
CREATE TABLE IF NOT EXISTS document_links (
    link_id         UUID PRIMARY KEY,
    entity_id       UUID NOT NULL REFERENCES legal_entity_profile (entity_id),
    party_id        UUID NOT NULL REFERENCES parties (party_id),
    header_id       UUID REFERENCES commercial_headers_v2 (header_id),
    statement_id    UUID REFERENCES customer_statements (statement_id),
    token_sha256    CHAR(64) NOT NULL UNIQUE,
    expires_at      TIMESTAMPTZ NOT NULL,
    created_command_id UUID NOT NULL,
    created_by_kind VARCHAR(24) NOT NULL,
    created_by_id   UUID NOT NULL,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    revoked_command_id UUID,
    revoked_at      TIMESTAMPTZ,
    CHECK ((header_id IS NULL) <> (statement_id IS NULL)),
    CHECK (expires_at > created_at),
    CHECK ((revoked_at IS NULL) = (revoked_command_id IS NULL))
);
CREATE INDEX IF NOT EXISTS idx_document_links_header
    ON document_links (header_id, created_at DESC) WHERE header_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_document_links_statement
    ON document_links (statement_id, created_at DESC) WHERE statement_id IS NOT NULL;

-- The only change a link ever sees is being revoked, once.
CREATE OR REPLACE FUNCTION document_links_guard() RETURNS trigger AS $$
BEGIN
    IF TG_OP = 'DELETE' OR OLD.revoked_at IS NOT NULL
       OR to_jsonb(NEW) - 'revoked_at' - 'revoked_command_id'
          IS DISTINCT FROM to_jsonb(OLD) - 'revoked_at' - 'revoked_command_id' THEN
        RAISE EXCEPTION 'append_only_violation:document_links';
    END IF;
    RETURN NEW;
END
$$ LANGUAGE plpgsql;
DROP TRIGGER IF EXISTS document_links_guard ON document_links;
CREATE TRIGGER document_links_guard BEFORE UPDATE OR DELETE ON document_links
    FOR EACH ROW EXECUTE FUNCTION document_links_guard();
DROP TRIGGER IF EXISTS document_links_no_truncate ON document_links;
CREATE TRIGGER document_links_no_truncate BEFORE TRUNCATE ON document_links
    FOR EACH STATEMENT EXECUTE FUNCTION documents_out_append_only();

-- What was opened and when. Nothing about who opened it.
CREATE TABLE IF NOT EXISTS document_link_views (
    view_id         BIGSERIAL PRIMARY KEY,
    link_id         UUID NOT NULL REFERENCES document_links (link_id),
    entity_id       UUID NOT NULL,
    kind            VARCHAR(8) NOT NULL,
    viewed_at       TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CHECK (kind IN ('PAGE', 'PDF'))
);
CREATE INDEX IF NOT EXISTS idx_document_link_views_link
    ON document_link_views (link_id, kind, viewed_at DESC);
DROP TRIGGER IF EXISTS document_link_views_append_only ON document_link_views;
CREATE TRIGGER document_link_views_append_only BEFORE UPDATE OR DELETE ON document_link_views
    FOR EACH ROW EXECUTE FUNCTION documents_out_append_only();
DROP TRIGGER IF EXISTS document_link_views_no_truncate ON document_link_views;
CREATE TRIGGER document_link_views_no_truncate BEFORE TRUNCATE ON document_link_views
    FOR EACH STATEMENT EXECUTE FUNCTION documents_out_append_only();
