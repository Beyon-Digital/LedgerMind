-- A firm's setup templates (spec suite-payments-onboarding-workbench,
-- requirement 11; ADR-0018 for firms).
--
-- A template is what a firm starts a client's books with: a chart of accounts
-- and the setup steps its clients do not need. It belongs to the firm, never
-- to a workspace, and holds no client data. Applying one is a command in the
-- client's workspace, recorded there; this table only keeps the template.
CREATE TABLE IF NOT EXISTS global_catalog.firm_templates (
    id UUID PRIMARY KEY,
    firm_id UUID NOT NULL REFERENCES global_catalog.firms (id),
    name TEXT NOT NULL CHECK (char_length(btrim(name)) BETWEEN 1 AND 120),
    description TEXT NOT NULL DEFAULT '' CHECK (char_length(description) <= 500),
    -- [{"code", "name", "type", "parent"}], already checked for duplicate
    -- codes, unknown types and loops of parents when it was saved.
    accounts JSONB NOT NULL CHECK (jsonb_typeof(accounts) = 'array'),
    -- The optional setup steps this firm's clients do not need.
    not_needed TEXT[] NOT NULL DEFAULT '{}'
        CHECK (not_needed <@ ARRAY['tax_registration', 'opening_balances', 'bank_account']),
    status TEXT NOT NULL DEFAULT 'ACTIVE' CHECK (status IN ('ACTIVE', 'ARCHIVED')),
    version INTEGER NOT NULL DEFAULT 1 CHECK (version > 0),
    created_by UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_by UUID NOT NULL,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
CREATE UNIQUE INDEX IF NOT EXISTS firm_templates_name
    ON global_catalog.firm_templates (firm_id, lower(btrim(name))) WHERE status = 'ACTIVE';
CREATE INDEX IF NOT EXISTS firm_templates_firm_idx
    ON global_catalog.firm_templates (firm_id, updated_at DESC);

-- Template changes are recorded in the transaction that makes them.
-- Append-only, like firm_audit (whose action list is closed).
CREATE TABLE IF NOT EXISTS global_catalog.firm_template_events (
    id BIGSERIAL PRIMARY KEY,
    template_id UUID NOT NULL,
    firm_id UUID NOT NULL,
    actor_user_id UUID NOT NULL,
    action TEXT NOT NULL CHECK (action IN ('CREATED', 'UPDATED', 'ARCHIVED')),
    version INTEGER NOT NULL,
    detail JSONB NOT NULL DEFAULT '{}'::jsonb,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
CREATE INDEX IF NOT EXISTS firm_template_events_template_idx
    ON global_catalog.firm_template_events (template_id, id DESC);
CREATE OR REPLACE FUNCTION global_catalog.reject_firm_template_event_mutation()
RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN RAISE EXCEPTION 'firm_template_events is append-only'; END; $$;
DROP TRIGGER IF EXISTS firm_template_events_append_only ON global_catalog.firm_template_events;
CREATE TRIGGER firm_template_events_append_only
    BEFORE UPDATE OR DELETE OR TRUNCATE ON global_catalog.firm_template_events
    FOR EACH STATEMENT EXECUTE FUNCTION global_catalog.reject_firm_template_event_mutation();
