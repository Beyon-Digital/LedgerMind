-- Who does not want email, and what was said about an unpaid invoice
-- (spec suite-docs-email-reports, sections 3 and 4). Both are history.
CREATE TABLE IF NOT EXISTS party_email_preferences (
    seq             BIGSERIAL PRIMARY KEY,
    entity_id       UUID NOT NULL REFERENCES legal_entity_profile (entity_id),
    party_id        UUID NOT NULL REFERENCES parties (party_id),
    scope           VARCHAR(10) NOT NULL,
    action          VARCHAR(8) NOT NULL,
    reason          VARCHAR(255),
    -- Exactly one says who asked: a person's command, or the customer's link.
    command_id      UUID,
    recorded_by_id  UUID,
    link_id         UUID REFERENCES document_links (link_id),
    recorded_at     TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CHECK (scope IN ('REMINDERS', 'ALL')),
    CHECK (action IN ('OPT_OUT', 'OPT_IN')),
    CHECK ((command_id IS NULL) <> (link_id IS NULL)),
    -- A link can only stop reminders. A person opts a customer back in.
    CHECK (link_id IS NULL OR (action = 'OPT_OUT' AND scope = 'REMINDERS'))
);
CREATE INDEX IF NOT EXISTS idx_party_email_preferences_party
    ON party_email_preferences (party_id, scope, seq DESC);

-- Whether a customer's family is blocked for `wanted`. An opt-out on any member
-- blocks them all, until an opt-in for the same scope is recorded after it on
-- the surviving party. A merge records nothing, so it never clears one.
CREATE OR REPLACE FUNCTION party_email_blocked(p uuid, wanted text) RETURNS boolean
LANGUAGE sql STABLE AS $$
    SELECT EXISTS (
        SELECT 1
        FROM (SELECT DISTINCT ON (e.party_id, e.scope) e.scope, e.action, e.seq
              FROM party_email_preferences e
              WHERE e.party_id IN (SELECT party_family(p))
                AND (e.scope = 'ALL' OR e.scope = wanted)
              ORDER BY e.party_id, e.scope, e.seq DESC) latest
        WHERE latest.action = 'OPT_OUT'
          AND NOT EXISTS (SELECT 1 FROM party_email_preferences i
                          WHERE i.party_id = resolve_party(p) AND i.scope = latest.scope
                            AND i.action = 'OPT_IN' AND i.seq > latest.seq))
$$;

-- One reminder sent, or passed over and why.
CREATE TABLE IF NOT EXISTS dunning_notices (
    notice_id       UUID PRIMARY KEY,
    entity_id       UUID NOT NULL REFERENCES legal_entity_profile (entity_id),
    open_item_id    UUID NOT NULL REFERENCES ar_open_items (open_item_id),
    header_id       UUID NOT NULL REFERENCES commercial_headers_v2 (header_id),
    party_id        UUID NOT NULL REFERENCES parties (party_id),
    -- Days from the due date for a scheduled step; null for a manual reminder.
    offset_days     INTEGER,
    policy_revision INTEGER,
    run_date        DATE NOT NULL,
    status          VARCHAR(8) NOT NULL,
    skip_reason     VARCHAR(255),
    tone            VARCHAR(8) NOT NULL,
    open_amount     NUMERIC(28,4) NOT NULL,
    currency        VARCHAR(3) NOT NULL,
    due_date        DATE NOT NULL,
    intent_id       UUID REFERENCES delivery_intents (intent_id),
    created_command_id UUID NOT NULL,
    created_by_kind VARCHAR(24) NOT NULL,
    created_by_id   UUID NOT NULL,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CHECK (status IN ('QUEUED', 'SKIPPED')),
    CHECK (tone IN ('FRIENDLY', 'FIRM', 'FINAL')),
    CHECK ((status = 'QUEUED') = (intent_id IS NOT NULL)),
    CHECK ((status = 'SKIPPED') = (skip_reason IS NOT NULL)),
    CHECK ((offset_days IS NULL) = (policy_revision IS NULL))
);
-- Never twice for one step, and one manual reminder a day.
CREATE UNIQUE INDEX IF NOT EXISTS uq_dunning_notices_step
    ON dunning_notices (open_item_id, offset_days) WHERE offset_days IS NOT NULL;
CREATE UNIQUE INDEX IF NOT EXISTS uq_dunning_notices_manual
    ON dunning_notices (open_item_id, run_date) WHERE offset_days IS NULL;
CREATE UNIQUE INDEX IF NOT EXISTS uq_dunning_notices_intent
    ON dunning_notices (intent_id) WHERE intent_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_dunning_notices_party
    ON dunning_notices (entity_id, party_id, created_at DESC);

DO $$
DECLARE t text;
BEGIN
    FOREACH t IN ARRAY ARRAY['party_email_preferences', 'dunning_notices'] LOOP
        EXECUTE format('DROP TRIGGER IF EXISTS %I ON %I', t || '_append_only', t);
        EXECUTE format('CREATE TRIGGER %I BEFORE UPDATE OR DELETE ON %I FOR EACH ROW '
                       'EXECUTE FUNCTION documents_out_append_only()', t || '_append_only', t);
        EXECUTE format('DROP TRIGGER IF EXISTS %I ON %I', t || '_no_truncate', t);
        EXECUTE format('CREATE TRIGGER %I BEFORE TRUNCATE ON %I FOR EACH STATEMENT '
                       'EXECUTE FUNCTION documents_out_append_only()', t || '_no_truncate', t);
    END LOOP;
END
$$;
