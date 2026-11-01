CREATE TABLE IF NOT EXISTS gst_draft_revisions (
 entity_id UUID NOT NULL REFERENCES legal_entity_profile(entity_id),
 period VARCHAR(7) NOT NULL CHECK (period ~ '^[0-9]{4}-[0-9]{2}$'),
 version INTEGER NOT NULL CHECK(version > 0),
 snapshot JSONB NOT NULL CHECK(jsonb_typeof(snapshot) = 'object'),
 snapshot_digest VARCHAR(64) NOT NULL,
 created_by UUID NOT NULL,
 command_id UUID NOT NULL UNIQUE,
 created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
 PRIMARY KEY(entity_id, period, version)
);
CREATE OR REPLACE FUNCTION reject_gst_draft_revision_mutation() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN RAISE EXCEPTION 'gst_draft_revisions are append-only'; END; $$;
CREATE TRIGGER gst_drafts_append_only BEFORE UPDATE OR DELETE ON gst_draft_revisions
 FOR EACH ROW EXECUTE FUNCTION reject_gst_draft_revision_mutation();
CREATE TRIGGER gst_drafts_no_truncate BEFORE TRUNCATE ON gst_draft_revisions
 FOR EACH STATEMENT EXECUTE FUNCTION reject_gst_draft_revision_mutation();
