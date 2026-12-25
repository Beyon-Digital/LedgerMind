-- The parent of an account, for a grouped chart (spec
-- suite-payments-onboarding-workbench, requirement 4: chart import).
--
-- `chart_of_accounts` is a frozen table shared by both lanes, so the grouping
-- lives beside it. A row means "this account sits under that one"; no row
-- means the account is at the top. The chart planner
-- (`finance/accounts/chart_plan.rs`) refuses loops and parents of another type
-- before it writes here; the CHECK below is the last line of defence against
-- the one-row loop.
CREATE TABLE IF NOT EXISTS chart_account_parents (
    account_id        UUID PRIMARY KEY REFERENCES chart_of_accounts (id),
    parent_account_id UUID NOT NULL REFERENCES chart_of_accounts (id),
    created_at        TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at        TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CHECK (account_id <> parent_account_id)
);
CREATE INDEX IF NOT EXISTS chart_account_parents_parent_idx
    ON chart_account_parents (parent_account_id);
