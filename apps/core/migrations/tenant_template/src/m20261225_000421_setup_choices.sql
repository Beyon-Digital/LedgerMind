-- Which setup steps a workspace does not need (spec
-- suite-payments-onboarding-workbench, requirement 6).
--
-- The setup checklist is worked out from the books. The one thing the books
-- cannot say is that a step does not apply to this company: it is not
-- registered for tax, it brings no balances in, it has no bank account yet.
-- A person who keeps the books, or a firm's template, says so here. This is
-- the workspace's standing configuration, written by a command with a receipt;
-- it is not a record of who has seen or dismissed what.
CREATE TABLE IF NOT EXISTS setup_choices (
    step            VARCHAR(32) PRIMARY KEY
                    CHECK (step IN ('tax_registration', 'opening_balances', 'bank_account')),
    not_needed      BOOLEAN NOT NULL,
    -- Who chose: a person directly, or a firm's template applied here.
    source          VARCHAR(16) NOT NULL CHECK (source IN ('PERSON', 'TEMPLATE')),
    template_id     UUID,
    set_command_id  UUID NOT NULL,
    set_by_kind     VARCHAR(24) NOT NULL,
    set_by_id       UUID NOT NULL,
    set_at          TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    CHECK ((source = 'TEMPLATE') = (template_id IS NOT NULL))
);
