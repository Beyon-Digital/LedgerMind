-- Several GST registrations in one workspace (spec india-gst-returns,
-- several-gstins-and-late-credit.md, part A). The registration a workspace
-- already has keeps its codes and accounts: its suffix is empty and it is the
-- default. Adding a column with a constant default rewrites no row and fires
-- no trigger.
ALTER TABLE tenant_tax_registrations
    DROP CONSTRAINT IF EXISTS tenant_tax_registrations_pack_id_jurisdiction_key,
    -- What its tax codes and suggested accounts end with, such as '-29'.
    ADD COLUMN IF NOT EXISTS code_suffix VARCHAR(7) NOT NULL DEFAULT '',
    -- The one a document uses when nothing on it says otherwise.
    ADD COLUMN IF NOT EXISTS is_default BOOLEAN NOT NULL DEFAULT TRUE;
ALTER TABLE tenant_tax_registrations ALTER COLUMN is_default SET DEFAULT FALSE;
CREATE UNIQUE INDEX IF NOT EXISTS tenant_tax_registrations_suffix
    ON tenant_tax_registrations (pack_id, jurisdiction, code_suffix);
CREATE UNIQUE INDEX IF NOT EXISTS tenant_tax_registrations_default
    ON tenant_tax_registrations (pack_id, jurisdiction) WHERE is_default;
CREATE UNIQUE INDEX IF NOT EXISTS tenant_tax_registrations_number
    ON tenant_tax_registrations (pack_id, jurisdiction, upper(registration_number))
    WHERE registration_number <> '';

-- The registration whose place of business a number series is for.
ALTER TABLE commercial_document_series
    ADD COLUMN IF NOT EXISTS tax_registration_id UUID
        REFERENCES tenant_tax_registrations (id);

-- A working-paper draft of one registration has revisions of its own. Every
-- draft so far belongs to the period as a whole: its scope is empty.
ALTER TABLE gst_draft_revisions
    ADD COLUMN IF NOT EXISTS scope VARCHAR(36) NOT NULL DEFAULT '';
ALTER TABLE gst_draft_revisions DROP CONSTRAINT IF EXISTS gst_draft_revisions_pkey;
ALTER TABLE gst_draft_revisions
    ADD CONSTRAINT gst_draft_revisions_pkey PRIMARY KEY (entity_id, period, scope, version);
