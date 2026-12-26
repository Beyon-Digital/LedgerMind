-- The email pinned for one delivery (spec suite-docs-email-reports, section 1):
-- written once, with the intent, so every retry sends the same bytes. The body
-- holds a placeholder where the link goes; no working link is stored.
CREATE TABLE IF NOT EXISTS delivery_messages (
    intent_id       UUID PRIMARY KEY REFERENCES delivery_intents (intent_id),
    entity_id       UUID NOT NULL,
    link_id         UUID NOT NULL REFERENCES document_links (link_id),
    purpose         VARCHAR(10) NOT NULL,
    subject         VARCHAR(200) NOT NULL,
    body_html       TEXT NOT NULL,
    body_sha256     CHAR(64) NOT NULL,
    created_command_id UUID NOT NULL,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CHECK (purpose IN ('DOCUMENT', 'REMINDER')),
    CHECK (body_html LIKE '%{{document-link}}%')
);
CREATE INDEX IF NOT EXISTS idx_delivery_messages_link ON delivery_messages (link_id);
DROP TRIGGER IF EXISTS delivery_messages_append_only ON delivery_messages;
CREATE TRIGGER delivery_messages_append_only BEFORE UPDATE OR DELETE ON delivery_messages
    FOR EACH ROW EXECUTE FUNCTION documents_out_append_only();
DROP TRIGGER IF EXISTS delivery_messages_no_truncate ON delivery_messages;
CREATE TRIGGER delivery_messages_no_truncate BEFORE TRUNCATE ON delivery_messages
    FOR EACH STATEMENT EXECUTE FUNCTION documents_out_append_only();
