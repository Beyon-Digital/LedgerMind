-- Budgets for income and spending (spec suite-docs-email-reports, section 11).
-- Everything here is history: a change is a new revision with its whole set of
-- lines, and a status is an event. Nothing is updated or deleted.
CREATE TABLE IF NOT EXISTS gl_budgets (
    budget_id       UUID PRIMARY KEY,
    entity_id       UUID NOT NULL REFERENCES legal_entity_profile (entity_id),
    book_id         UUID NOT NULL REFERENCES books (id),
    fiscal_year_id  UUID NOT NULL REFERENCES fiscal_years (id),
    name            VARCHAR(120) NOT NULL,
    created_command_id UUID NOT NULL,
    created_by_kind VARCHAR(24) NOT NULL,
    created_by_id   UUID NOT NULL,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CHECK (btrim(name) <> '')
);
CREATE UNIQUE INDEX IF NOT EXISTS uq_gl_budgets_name
    ON gl_budgets (fiscal_year_id, lower(name));
CREATE INDEX IF NOT EXISTS idx_gl_budgets_entity ON gl_budgets (entity_id, fiscal_year_id);

CREATE TABLE IF NOT EXISTS gl_budget_revisions (
    budget_id       UUID NOT NULL REFERENCES gl_budgets (budget_id),
    revision        INTEGER NOT NULL,
    lines_digest    VARCHAR(64) NOT NULL,
    created_command_id UUID NOT NULL,
    created_by_kind VARCHAR(24) NOT NULL,
    created_by_id   UUID NOT NULL,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (budget_id, revision),
    CHECK (revision > 0),
    CHECK (length(lines_digest) = 64)
);

-- One amount for an account and a period, in the functional currency and in the
-- account's natural sign.
CREATE TABLE IF NOT EXISTS gl_budget_lines (
    budget_id        UUID NOT NULL,
    revision         INTEGER NOT NULL,
    account_id       UUID NOT NULL REFERENCES chart_of_accounts (id),
    fiscal_period_id UUID NOT NULL REFERENCES fiscal_periods (id),
    amount           NUMERIC(28,4) NOT NULL,
    PRIMARY KEY (budget_id, revision, account_id, fiscal_period_id),
    FOREIGN KEY (budget_id, revision) REFERENCES gl_budget_revisions (budget_id, revision)
);

CREATE TABLE IF NOT EXISTS gl_budget_status_events (
    seq             BIGSERIAL PRIMARY KEY,
    budget_id       UUID NOT NULL REFERENCES gl_budgets (budget_id),
    status          VARCHAR(8) NOT NULL,
    command_id      UUID NOT NULL,
    set_by_kind     VARCHAR(24) NOT NULL,
    set_by_id       UUID NOT NULL,
    set_at          TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CHECK (status IN ('DRAFT', 'ACTIVE', 'RETIRED')),
    -- Each at most once, so a budget never goes back.
    UNIQUE (budget_id, status)
);

DO $$
DECLARE t text;
BEGIN
    FOREACH t IN ARRAY ARRAY['gl_budgets', 'gl_budget_revisions', 'gl_budget_lines',
                             'gl_budget_status_events'] LOOP
        EXECUTE format('DROP TRIGGER IF EXISTS %I ON %I', t || '_append_only', t);
        EXECUTE format('CREATE TRIGGER %I BEFORE UPDATE OR DELETE ON %I FOR EACH ROW '
                       'EXECUTE FUNCTION finance_reporting_append_only()', t || '_append_only', t);
        EXECUTE format('DROP TRIGGER IF EXISTS %I ON %I', t || '_no_truncate', t);
        EXECUTE format('CREATE TRIGGER %I BEFORE TRUNCATE ON %I FOR EACH STATEMENT '
                       'EXECUTE FUNCTION finance_reporting_append_only()', t || '_no_truncate', t);
    END LOOP;
END
$$;
