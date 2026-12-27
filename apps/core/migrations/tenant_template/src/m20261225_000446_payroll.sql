-- Payroll (spec payroll-india, requirements 2, 3, 5, 7, 12). What each person
-- is paid is kept in these tables only; the ledger gets one journal by account.

CREATE TABLE IF NOT EXISTS payroll_settings_revisions (
    entity_id             UUID NOT NULL REFERENCES legal_entity_profile (entity_id),
    revision              INTEGER NOT NULL CHECK (revision > 0),
    -- Posting role to chart account id.
    account_map           JSONB NOT NULL,
    pay_day               SMALLINT CHECK (pay_day BETWEEN 1 AND 31),
    pf_establishment_code VARCHAR(40),
    esi_employer_code     VARCHAR(40),
    -- State code to registration number.
    pt_registrations      JSONB NOT NULL DEFAULT '{}'::jsonb,
    bank_account_id       UUID REFERENCES bank_accounts (bank_account_id),
    created_command_id    UUID NOT NULL,
    created_by_id         UUID NOT NULL,
    created_at            TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (entity_id, revision)
);

-- An employee's name is their party's; how they are paid is here.
CREATE TABLE IF NOT EXISTS payroll_employees (
    employee_id        UUID PRIMARY KEY,
    entity_id          UUID NOT NULL REFERENCES legal_entity_profile (entity_id),
    party_id           UUID NOT NULL REFERENCES parties (party_id),
    employee_code      VARCHAR(32) NOT NULL
                       CHECK (employee_code ~ '^[A-Z0-9][A-Z0-9_./-]{0,31}$'),
    created_command_id UUID NOT NULL,
    created_at         TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (entity_id, employee_code),
    UNIQUE (entity_id, party_id)
);

CREATE TABLE IF NOT EXISTS payroll_employee_revisions (
    employee_id        UUID NOT NULL REFERENCES payroll_employees (employee_id),
    revision           INTEGER NOT NULL CHECK (revision > 0),
    effective_from     DATE NOT NULL,
    joined_on          DATE,
    exit_on            DATE,
    work_state         VARCHAR(2),
    pt_category        VARCHAR(24) NOT NULL DEFAULT 'DEFAULT',
    pf_member          BOOLEAN NOT NULL DEFAULT FALSE,
    uan                VARCHAR(12),
    pf_on_actual       BOOLEAN NOT NULL DEFAULT FALSE,
    esi_number         VARCHAR(17),
    beneficiary_id     UUID REFERENCES beneficiary_details (beneficiary_id),
    created_command_id UUID NOT NULL,
    created_by_id      UUID NOT NULL,
    created_at         TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (employee_id, revision),
    CHECK (exit_on IS NULL OR joined_on IS NULL OR exit_on >= joined_on)
);

-- A register prepared elsewhere: its cells, and the columns a person confirmed.
CREATE TABLE IF NOT EXISTS payroll_registers (
    register_id        UUID PRIMARY KEY,
    entity_id          UUID NOT NULL REFERENCES legal_entity_profile (entity_id),
    period_month       DATE NOT NULL CHECK (EXTRACT(DAY FROM period_month) = 1),
    file_name          VARCHAR(255) NOT NULL,
    file_sha256        CHAR(64) NOT NULL,
    state              VARCHAR(12) NOT NULL DEFAULT 'READ',
    grid               JSONB,
    layout             JSONB,
    heading_row        INTEGER CHECK (heading_row > 0),
    columns            JSONB,
    mapped_by_id       UUID,
    mapped_at          TIMESTAMPTZ,
    run_id             UUID,
    created_command_id UUID NOT NULL,
    created_by_id      UUID NOT NULL,
    created_at         TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at         TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    row_version        BIGINT NOT NULL DEFAULT 1,
    CHECK (state IN ('READ','MAPPED','ACCEPTED','DISCARDED')),
    -- Discarding erases what the file said.
    CHECK ((state = 'DISCARDED') = (grid IS NULL)),
    CHECK ((state = 'DISCARDED') = (layout IS NULL)),
    CHECK (num_nulls(heading_row, columns, mapped_by_id, mapped_at) IN (0, 4)),
    CHECK (state NOT IN ('MAPPED','ACCEPTED') OR columns IS NOT NULL),
    CHECK ((state = 'ACCEPTED') = (run_id IS NOT NULL))
);
CREATE INDEX IF NOT EXISTS idx_payroll_registers_list
    ON payroll_registers (entity_id, period_month DESC, created_at DESC);

CREATE TABLE IF NOT EXISTS payroll_runs (
    run_id              UUID PRIMARY KEY,
    entity_id           UUID NOT NULL REFERENCES legal_entity_profile (entity_id),
    book_id             UUID NOT NULL REFERENCES books (id),
    period_month        DATE NOT NULL CHECK (EXTRACT(DAY FROM period_month) = 1),
    kind                VARCHAR(12) NOT NULL CHECK (kind IN ('REGULAR','ADJUSTMENT')),
    source              VARCHAR(12) NOT NULL CHECK (source IN ('REGISTER','COMPUTED')),
    state               VARCHAR(12) NOT NULL DEFAULT 'DRAFT',
    currency            VARCHAR(3) NOT NULL,
    compute_version     BIGINT NOT NULL DEFAULT 1 CHECK (compute_version > 0),
    digest              CHAR(64) NOT NULL,
    -- The pack versions a computed run was computed with.
    pins                JSONB NOT NULL DEFAULT '{}'::jsonb,
    approval_id         UUID REFERENCES approvals (approval_id),
    journal_id          UUID REFERENCES book_journals (id),
    reversal_journal_id UUID REFERENCES book_journals (id),
    created_command_id  UUID NOT NULL,
    created_by_id       UUID NOT NULL,
    created_at          TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at          TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    row_version         BIGINT NOT NULL DEFAULT 1,
    CHECK (state IN ('DRAFT','SUBMITTED','APPROVED','POSTED','REVERSED','DISCARDED')),
    CHECK ((state IN ('POSTED','REVERSED')) = (journal_id IS NOT NULL)),
    CHECK ((state = 'REVERSED') = (reversal_journal_id IS NOT NULL)),
    CHECK (state NOT IN ('SUBMITTED','APPROVED','POSTED','REVERSED') OR approval_id IS NOT NULL)
);
CREATE UNIQUE INDEX IF NOT EXISTS uq_payroll_runs_live_regular
    ON payroll_runs (entity_id, period_month)
    WHERE kind = 'REGULAR' AND state NOT IN ('DISCARDED','REVERSED');
CREATE INDEX IF NOT EXISTS idx_payroll_runs_list
    ON payroll_runs (entity_id, period_month DESC, created_at DESC);

ALTER TABLE payroll_registers DROP CONSTRAINT IF EXISTS payroll_registers_run_fk;
ALTER TABLE payroll_registers ADD CONSTRAINT payroll_registers_run_fk
    FOREIGN KEY (run_id) REFERENCES payroll_runs (run_id);

CREATE TABLE IF NOT EXISTS payroll_run_lines (
    run_id           UUID NOT NULL REFERENCES payroll_runs (run_id),
    employee_id      UUID NOT NULL REFERENCES payroll_employees (employee_id),
    entity_id        UUID NOT NULL,
    gross            NUMERIC(28,4) NOT NULL,
    pf_employee      NUMERIC(28,4) NOT NULL,
    esi_employee     NUMERIC(28,4) NOT NULL,
    professional_tax NUMERIC(28,4) NOT NULL,
    income_tax       NUMERIC(28,4) NOT NULL,
    other_deductions NUMERIC(28,4) NOT NULL,
    net              NUMERIC(28,4) NOT NULL,
    pf_employer      NUMERIC(28,4) NOT NULL,
    esi_employer     NUMERIC(28,4) NOT NULL,
    -- For a computed run: what was given, each component, and how it was reached.
    inputs           JSONB NOT NULL DEFAULT '{}'::jsonb,
    components       JSONB NOT NULL DEFAULT '[]'::jsonb,
    exceptions       JSONB NOT NULL DEFAULT '[]'::jsonb,
    trace            JSONB NOT NULL DEFAULT '{}'::jsonb,
    PRIMARY KEY (run_id, employee_id),
    CHECK (net = gross - pf_employee - esi_employee - professional_tax - income_tax
                 - other_deductions)
);
CREATE INDEX IF NOT EXISTS idx_payroll_run_lines_employee
    ON payroll_run_lines (employee_id);

CREATE TABLE IF NOT EXISTS payroll_run_events (
    run_id     UUID NOT NULL REFERENCES payroll_runs (run_id),
    seq        INTEGER NOT NULL CHECK (seq > 0),
    kind       VARCHAR(16) NOT NULL,
    note       VARCHAR(500),
    command_id UUID NOT NULL,
    actor_id   UUID NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (run_id, seq)
);

-- Salaries the bank has paid. Every line names the journal that booked it; the
-- lines of one payment share one unless a person asked for one each.
CREATE TABLE IF NOT EXISTS payroll_salary_payments (
    payment_id         UUID PRIMARY KEY,
    entity_id          UUID NOT NULL REFERENCES legal_entity_profile (entity_id),
    paid_on            DATE NOT NULL,
    bank_account_id    UUID NOT NULL REFERENCES bank_accounts (bank_account_id),
    reference          VARCHAR(64) NOT NULL DEFAULT '',
    total              NUMERIC(28,4) NOT NULL CHECK (total > 0),
    payment_run_id     UUID REFERENCES payment_runs (run_id),
    created_command_id UUID NOT NULL,
    created_by_id      UUID NOT NULL,
    created_at         TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
CREATE INDEX IF NOT EXISTS idx_payroll_salary_payments_list
    ON payroll_salary_payments (entity_id, paid_on DESC, payment_id);

CREATE TABLE IF NOT EXISTS payroll_salary_payment_lines (
    payment_id  UUID NOT NULL REFERENCES payroll_salary_payments (payment_id),
    employee_id UUID NOT NULL REFERENCES payroll_employees (employee_id),
    amount      NUMERIC(28,4) NOT NULL CHECK (amount > 0),
    journal_id  UUID NOT NULL REFERENCES book_journals (id),
    PRIMARY KEY (payment_id, employee_id)
);
CREATE INDEX IF NOT EXISTS idx_payroll_salary_payment_lines_employee
    ON payroll_salary_payment_lines (employee_id);

CREATE TABLE IF NOT EXISTS payroll_salary_payment_reversals (
    payment_id         UUID PRIMARY KEY REFERENCES payroll_salary_payments (payment_id),
    reversed_on        DATE NOT NULL,
    reason             VARCHAR(500) NOT NULL,
    created_command_id UUID NOT NULL,
    created_by_id      UUID NOT NULL,
    created_at         TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE OR REPLACE FUNCTION payroll_append_only() RETURNS trigger AS $$
BEGIN
    RAISE EXCEPTION 'append_only_violation:%', TG_TABLE_NAME;
END
$$ LANGUAGE plpgsql;

DO $$
DECLARE t TEXT;
BEGIN
    FOREACH t IN ARRAY ARRAY['payroll_settings_revisions', 'payroll_employees',
        'payroll_employee_revisions', 'payroll_run_events', 'payroll_salary_payments',
        'payroll_salary_payment_lines', 'payroll_salary_payment_reversals']
    LOOP
        EXECUTE format('DROP TRIGGER IF EXISTS payroll_append_only ON %I', t);
        EXECUTE format('CREATE TRIGGER payroll_append_only BEFORE UPDATE OR DELETE ON %I '
            'FOR EACH ROW EXECUTE FUNCTION payroll_append_only()', t);
    END LOOP;
END
$$;

CREATE OR REPLACE FUNCTION payroll_registers_guard() RETURNS trigger AS $$
BEGIN
    IF TG_OP = 'DELETE' THEN
        RAISE EXCEPTION 'append_only_violation:payroll_registers';
    END IF;
    IF NEW.row_version <> OLD.row_version + 1 THEN
        RAISE EXCEPTION 'row_version_violation:payroll_registers';
    END IF;
    IF (NEW.register_id, NEW.entity_id, NEW.period_month, NEW.file_name, NEW.file_sha256,
        NEW.created_command_id, NEW.created_by_id, NEW.created_at)
       IS DISTINCT FROM
       (OLD.register_id, OLD.entity_id, OLD.period_month, OLD.file_name, OLD.file_sha256,
        OLD.created_command_id, OLD.created_by_id, OLD.created_at)
       OR (NEW.grid IS NOT NULL AND NEW.grid IS DISTINCT FROM OLD.grid) THEN
        RAISE EXCEPTION 'frozen_column_violation:payroll_registers';
    END IF;
    IF NOT ((OLD.state = 'READ' AND NEW.state IN ('MAPPED','DISCARDED'))
         OR (OLD.state = 'MAPPED' AND NEW.state IN ('MAPPED','ACCEPTED','DISCARDED'))) THEN
        RAISE EXCEPTION 'payroll_registers state % -> % is not permitted', OLD.state, NEW.state;
    END IF;
    RETURN NEW;
END
$$ LANGUAGE plpgsql;
DROP TRIGGER IF EXISTS payroll_registers_guard ON payroll_registers;
CREATE TRIGGER payroll_registers_guard BEFORE UPDATE OR DELETE ON payroll_registers
    FOR EACH ROW EXECUTE FUNCTION payroll_registers_guard();

CREATE OR REPLACE FUNCTION payroll_runs_guard() RETURNS trigger AS $$
BEGIN
    IF TG_OP = 'DELETE' THEN
        RAISE EXCEPTION 'append_only_violation:payroll_runs';
    END IF;
    IF NEW.row_version <> OLD.row_version + 1 THEN
        RAISE EXCEPTION 'row_version_violation:payroll_runs';
    END IF;
    IF (NEW.run_id, NEW.entity_id, NEW.book_id, NEW.period_month, NEW.kind, NEW.source,
        NEW.currency, NEW.created_command_id, NEW.created_by_id, NEW.created_at)
       IS DISTINCT FROM
       (OLD.run_id, OLD.entity_id, OLD.book_id, OLD.period_month, OLD.kind, OLD.source,
        OLD.currency, OLD.created_command_id, OLD.created_by_id, OLD.created_at) THEN
        RAISE EXCEPTION 'frozen_column_violation:payroll_runs';
    END IF;
    -- What was computed changes only while the run is a draft.
    IF (NEW.compute_version, NEW.digest, NEW.pins)
       IS DISTINCT FROM (OLD.compute_version, OLD.digest, OLD.pins)
       AND NOT (OLD.state = 'DRAFT' AND NEW.state = 'DRAFT'
                AND NEW.compute_version = OLD.compute_version + 1) THEN
        RAISE EXCEPTION 'computed_run_violation:payroll_runs';
    END IF;
    IF OLD.journal_id IS NOT NULL AND
       (NEW.journal_id, NEW.approval_id) IS DISTINCT FROM (OLD.journal_id, OLD.approval_id) THEN
        RAISE EXCEPTION 'posted_run_violation:payroll_runs';
    END IF;
    IF NOT ((OLD.state = 'DRAFT' AND NEW.state IN ('DRAFT','SUBMITTED','DISCARDED'))
         OR (OLD.state = 'SUBMITTED' AND NEW.state IN ('APPROVED','DRAFT'))
         OR (OLD.state = 'APPROVED' AND NEW.state IN ('POSTED','DRAFT'))
         OR (OLD.state = 'POSTED' AND NEW.state = 'REVERSED')) THEN
        RAISE EXCEPTION 'payroll_runs state % -> % is not permitted', OLD.state, NEW.state;
    END IF;
    RETURN NEW;
END
$$ LANGUAGE plpgsql;
DROP TRIGGER IF EXISTS payroll_runs_guard ON payroll_runs;
CREATE TRIGGER payroll_runs_guard BEFORE UPDATE OR DELETE ON payroll_runs
    FOR EACH ROW EXECUTE FUNCTION payroll_runs_guard();

-- A line is written only while its run is a draft.
CREATE OR REPLACE FUNCTION payroll_run_lines_guard() RETURNS trigger AS $$
DECLARE owner UUID;
BEGIN
    IF TG_OP = 'DELETE' THEN owner := OLD.run_id; ELSE owner := NEW.run_id; END IF;
    IF NOT EXISTS (SELECT 1 FROM payroll_runs WHERE run_id = owner AND state = 'DRAFT') THEN
        RAISE EXCEPTION 'posted_line_violation:payroll_run_lines';
    END IF;
    IF TG_OP = 'UPDATE' AND NEW.run_id <> OLD.run_id THEN
        RAISE EXCEPTION 'frozen_column_violation:payroll_run_lines';
    END IF;
    IF TG_OP = 'DELETE' THEN RETURN OLD; END IF;
    RETURN NEW;
END
$$ LANGUAGE plpgsql;
DROP TRIGGER IF EXISTS payroll_run_lines_guard ON payroll_run_lines;
CREATE TRIGGER payroll_run_lines_guard BEFORE INSERT OR UPDATE OR DELETE ON payroll_run_lines
    FOR EACH ROW EXECUTE FUNCTION payroll_run_lines_guard();
