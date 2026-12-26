-- Who gave a catalog item its HSN/SAC code and tax category, and when
-- (spec india-tax-depth, requirements 2.4 and 2.8). One row per change by
-- either writer; the item always carries the latest row's new values. A row is
-- never changed or removed.
CREATE TABLE IF NOT EXISTS catalog_item_classifications (
    classification_id  UUID PRIMARY KEY,
    entity_id          UUID NOT NULL,
    catalog_item_id    UUID NOT NULL REFERENCES catalog_items (catalog_item_id),
    seq                INTEGER NOT NULL,
    writer             VARCHAR(8) NOT NULL,
    prev_hsn_sac       VARCHAR(8),
    prev_tax_category  VARCHAR(31),
    hsn_sac            VARCHAR(8),
    tax_category       VARCHAR(31),
    -- MODEL exactly when the command ran under an approved proposal.
    origin             VARCHAR(8) NOT NULL,
    confidence         NUMERIC(5,4),
    rationale          VARCHAR(500),
    approved_by_kind   VARCHAR(24) NOT NULL,
    approved_by_id     VARCHAR(64) NOT NULL,
    approval_id        UUID,
    policy_decision_id UUID,
    dictionary_version VARCHAR(31) NOT NULL,
    command_id         UUID NOT NULL,
    created_at         TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (catalog_item_id, seq),
    UNIQUE (command_id, catalog_item_id),
    CHECK (seq > 0),
    CHECK (writer IN ('UPSERT', 'CLASSIFY')),
    CHECK (origin IN ('PERSON', 'MODEL')),
    CHECK (confidence IS NULL OR (confidence >= 0 AND confidence <= 1)),
    CHECK ((origin = 'MODEL') = (approval_id IS NOT NULL)),
    CHECK (origin = 'MODEL' OR (confidence IS NULL AND rationale IS NULL))
);
CREATE INDEX IF NOT EXISTS idx_catalog_item_classifications_item
    ON catalog_item_classifications (entity_id, catalog_item_id, seq DESC);

-- Shared by the append-only tables of this spec.
CREATE OR REPLACE FUNCTION india_tax_append_only() RETURNS trigger AS $$
BEGIN
    RAISE EXCEPTION 'append_only_violation:%', TG_TABLE_NAME;
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS catalog_item_classifications_append_only ON catalog_item_classifications;
CREATE TRIGGER catalog_item_classifications_append_only
    BEFORE UPDATE OR DELETE ON catalog_item_classifications
    FOR EACH ROW EXECUTE FUNCTION india_tax_append_only();
