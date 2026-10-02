-- C02-followup — issued-document snapshot store (handoff §10.4):
-- `commercial_document_snapshots` persists the canonical snapshot bytes
-- the evidence locator addresses. Idempotent.
CREATE TABLE IF NOT EXISTS commercial_document_snapshots (
    header_id          UUID PRIMARY KEY REFERENCES commercial_headers_v2 (header_id),
    entity_id          UUID NOT NULL,
    document_kind      VARCHAR(32) NOT NULL,
    document_number    VARCHAR(64) NOT NULL,
    snapshot_digest    CHAR(64) NOT NULL,
    object_key         VARCHAR(255) NOT NULL,
    payload            TEXT NOT NULL,
    issued_command_id  UUID NOT NULL,
    created_at         TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (object_key)
);
CREATE INDEX IF NOT EXISTS idx_doc_snapshots_entity
    ON commercial_document_snapshots (entity_id, created_at);
