-- The operators' queue of AI requests and answers that a content check flagged
-- or a person reported. An item names its record and never holds any text.
CREATE TABLE IF NOT EXISTS global_catalog.moderation_items (
    id                UUID PRIMARY KEY,
    created_at        TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    status            TEXT NOT NULL DEFAULT 'open'
                      CHECK (status IN ('open', 'dismissed', 'actioned')),
    source            TEXT NOT NULL CHECK (source IN ('auto', 'report')),
    surface           TEXT NOT NULL CHECK (surface IN ('prompt', 'answer')),
    -- [{"name": text, "score": decimal text}]
    categories        JSONB NOT NULL DEFAULT '[]'::jsonb
                      CHECK (jsonb_typeof(categories) = 'array'),
    -- NULL for a relayed call, which names no workspace.
    tenant_id         UUID,
    user_id           UUID,
    -- NULL when the call was checked but not recorded.
    record_id         UUID,
    report_reason     TEXT CHECK (report_reason IS NULL OR length(report_reason) <= 500),
    resolved_at       TIMESTAMPTZ,
    resolved_by       TEXT,
    resolution_reason TEXT CHECK (resolution_reason IS NULL OR length(resolution_reason) <= 500),
    CHECK ((status = 'open') = (resolved_at IS NULL)),
    CHECK ((resolved_at IS NULL) = (resolved_by IS NULL))
);
CREATE INDEX IF NOT EXISTS moderation_items_status_idx
    ON global_catalog.moderation_items (status, created_at DESC, id DESC);
CREATE INDEX IF NOT EXISTS moderation_items_open_record_idx
    ON global_catalog.moderation_items (record_id) WHERE status = 'open';

CREATE TABLE IF NOT EXISTS global_catalog.moderation_notes (
    id         UUID PRIMARY KEY,
    item_id    UUID NOT NULL REFERENCES global_catalog.moderation_items (id),
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    created_by TEXT NOT NULL,
    note       TEXT NOT NULL CHECK (length(btrim(note)) BETWEEN 1 AND 2000)
);
CREATE INDEX IF NOT EXISTS moderation_notes_item_idx
    ON global_catalog.moderation_notes (item_id, created_at);
