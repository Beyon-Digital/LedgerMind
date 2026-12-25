-- Bank rules (spec bank-rules): how a kind of statement line is categorised.
-- A rule suggests; the entry itself is always made by
-- `banking.line.categorize`, so nothing here refers to a line or a journal.
CREATE TABLE IF NOT EXISTS bank_rules (
    rule_id         UUID PRIMARY KEY,
    entity_id       UUID NOT NULL REFERENCES legal_entity_profile (entity_id),
    name            VARCHAR(120) NOT NULL,
    status          VARCHAR(16) NOT NULL DEFAULT 'ACTIVE',
    -- Lowest first; equal priorities fall back to created_at, then rule_id.
    priority        INTEGER NOT NULL,
    -- The condition.
    direction       VARCHAR(4) NOT NULL,
    text_op         VARCHAR(16) NOT NULL,
    text_value      VARCHAR(255) NOT NULL,
    amount_min      NUMERIC(28,4),
    amount_max      NUMERIC(28,4),
    bank_account_id UUID REFERENCES bank_accounts (bank_account_id),
    -- The outcome.
    account_id      UUID NOT NULL REFERENCES chart_of_accounts (id),
    tax_code        VARCHAR(64),
    party_id        UUID REFERENCES parties (party_id),
    memo            VARCHAR(255),
    -- A person's standing instruction to post without a click. Off by default.
    -- `set_by` is who last saved the rule with it on: entries post as them.
    auto_apply        BOOLEAN NOT NULL DEFAULT FALSE,
    auto_apply_set_by UUID,
    auto_apply_set_at TIMESTAMPTZ,
    created_command_id  UUID NOT NULL,
    created_by_kind     VARCHAR(24) NOT NULL,
    created_by_id       UUID NOT NULL,
    created_at          TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_command_id  UUID NOT NULL,
    updated_by_kind     VARCHAR(24) NOT NULL,
    updated_by_id       UUID NOT NULL,
    updated_at          TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    archived_command_id UUID,
    archived_by_kind    VARCHAR(24),
    archived_by_id      UUID,
    archived_at         TIMESTAMPTZ,
    row_version     BIGINT NOT NULL DEFAULT 1,
    CHECK (status IN ('ACTIVE', 'ARCHIVED')),
    CHECK (priority > 0),
    CHECK (direction IN ('IN', 'OUT')),
    CHECK (text_op IN ('CONTAINS', 'EQUALS', 'STARTS_WITH')),
    CHECK (btrim(name) <> '' AND btrim(text_value) <> ''),
    CHECK (amount_min IS NULL OR amount_min > 0),
    CHECK (amount_max IS NULL OR amount_max > 0),
    CHECK (amount_min IS NULL OR amount_max IS NULL OR amount_min <= amount_max),
    -- `banking.line.categorize` needs a contact for tax.
    CHECK (tax_code IS NULL OR party_id IS NOT NULL),
    -- Only a journal is ever posted without a click, never a document.
    CHECK (NOT auto_apply OR (tax_code IS NULL AND (direction = 'IN' OR party_id IS NULL))),
    CHECK (auto_apply = (auto_apply_set_by IS NOT NULL)),
    CHECK (auto_apply = (auto_apply_set_at IS NOT NULL)),
    CHECK ((status = 'ARCHIVED') = (archived_at IS NOT NULL)),
    CHECK (row_version > 0)
);
CREATE UNIQUE INDEX IF NOT EXISTS uq_bank_rules_active_name
    ON bank_rules (entity_id, lower(name)) WHERE status = 'ACTIVE';
CREATE INDEX IF NOT EXISTS idx_bank_rules_order
    ON bank_rules (entity_id, status, priority, created_at, rule_id);

-- A rule is never deleted, and an archived one is never changed again.
CREATE OR REPLACE FUNCTION bank_rules_guard() RETURNS trigger AS $$
BEGIN
    IF TG_OP = 'DELETE' THEN
        RAISE EXCEPTION 'append_only_violation:bank_rules';
    END IF;
    IF OLD.status = 'ARCHIVED' THEN
        RAISE EXCEPTION 'archived_rule_violation:bank_rules';
    END IF;
    IF NEW.rule_id IS DISTINCT FROM OLD.rule_id
       OR NEW.entity_id IS DISTINCT FROM OLD.entity_id
       OR NEW.created_command_id IS DISTINCT FROM OLD.created_command_id
       OR NEW.created_by_kind IS DISTINCT FROM OLD.created_by_kind
       OR NEW.created_by_id IS DISTINCT FROM OLD.created_by_id
       OR NEW.created_at IS DISTINCT FROM OLD.created_at THEN
        RAISE EXCEPTION 'frozen_column_violation:bank_rules';
    END IF;
    IF NEW.row_version <> OLD.row_version + 1 THEN
        RAISE EXCEPTION 'row_version_violation:bank_rules';
    END IF;
    RETURN NEW;
END
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS bank_rules_guard ON bank_rules;
CREATE TRIGGER bank_rules_guard BEFORE UPDATE OR DELETE ON bank_rules
    FOR EACH ROW EXECUTE FUNCTION bank_rules_guard();
