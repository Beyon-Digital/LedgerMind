-- What payroll computed here needs (spec payroll-india, requirements 2.3, 2.4,
-- 3.4, 3.6): components, structures, what each employee is on, and what they
-- declared for income tax. Every change is a new revision.

CREATE TABLE IF NOT EXISTS payroll_component_revisions (
    entity_id          UUID NOT NULL REFERENCES legal_entity_profile (entity_id),
    code               VARCHAR(32) NOT NULL CHECK (code ~ '^[A-Z][A-Z0-9_]{0,31}$'),
    revision           INTEGER NOT NULL CHECK (revision > 0),
    name               VARCHAR(100) NOT NULL,
    kind               VARCHAR(10) NOT NULL CHECK (kind IN ('EARNING','DEDUCTION')),
    pf_wage            BOOLEAN NOT NULL,
    esi_wage           BOOLEAN NOT NULL,
    pt_wage            BOOLEAN NOT NULL,
    taxable            BOOLEAN NOT NULL,
    prorate            BOOLEAN NOT NULL,
    retired            BOOLEAN NOT NULL DEFAULT FALSE,
    created_command_id UUID NOT NULL,
    created_by_id      UUID NOT NULL,
    created_at         TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (entity_id, code, revision),
    -- What is kept back is no wage.
    CHECK (kind = 'EARNING' OR NOT (pf_wage OR esi_wage OR pt_wage OR taxable))
);

CREATE TABLE IF NOT EXISTS payroll_structure_revisions (
    structure_id       UUID NOT NULL,
    revision           INTEGER NOT NULL CHECK (revision > 0),
    entity_id          UUID NOT NULL REFERENCES legal_entity_profile (entity_id),
    name               VARCHAR(100) NOT NULL,
    -- [{code, calc: FIXED | PERCENT_OF, of, rate}], in the order shown.
    components         JSONB NOT NULL,
    created_command_id UUID NOT NULL,
    created_by_id      UUID NOT NULL,
    created_at         TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (structure_id, revision)
);
CREATE INDEX IF NOT EXISTS idx_payroll_structure_revisions_entity
    ON payroll_structure_revisions (entity_id, structure_id, revision DESC);

CREATE TABLE IF NOT EXISTS payroll_assignments (
    employee_id        UUID NOT NULL REFERENCES payroll_employees (employee_id),
    revision           INTEGER NOT NULL CHECK (revision > 0),
    effective_from     DATE NOT NULL,
    structure_id       UUID NOT NULL,
    structure_revision INTEGER NOT NULL,
    -- Component code to its monthly amount, for the fixed ones.
    amounts            JSONB NOT NULL,
    created_command_id UUID NOT NULL,
    created_by_id      UUID NOT NULL,
    created_at         TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (employee_id, revision),
    FOREIGN KEY (structure_id, structure_revision)
        REFERENCES payroll_structure_revisions (structure_id, revision)
);

CREATE TABLE IF NOT EXISTS payroll_tax_declarations (
    employee_id        UUID NOT NULL REFERENCES payroll_employees (employee_id),
    tax_year           VARCHAR(7) NOT NULL CHECK (tax_year ~ '^[0-9]{4}-[0-9]{2}$'),
    revision           INTEGER NOT NULL CHECK (revision > 0),
    regime             VARCHAR(3) NOT NULL CHECK (regime IN ('NEW','OLD')),
    -- Salary and tax of this year not in a run here: a previous employer, or
    -- months before payroll was kept here.
    previous_taxable   NUMERIC(28,4) NOT NULL DEFAULT 0 CHECK (previous_taxable >= 0),
    previous_tax       NUMERIC(28,4) NOT NULL DEFAULT 0 CHECK (previous_tax >= 0),
    other_income       NUMERIC(28,4) NOT NULL DEFAULT 0 CHECK (other_income >= 0),
    deductions         NUMERIC(28,4) NOT NULL DEFAULT 0 CHECK (deductions >= 0),
    created_command_id UUID NOT NULL,
    created_by_id      UUID NOT NULL,
    created_at         TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (employee_id, tax_year, revision)
);

DO $$
DECLARE t TEXT;
BEGIN
    FOREACH t IN ARRAY ARRAY['payroll_component_revisions', 'payroll_structure_revisions',
        'payroll_assignments', 'payroll_tax_declarations']
    LOOP
        EXECUTE format('DROP TRIGGER IF EXISTS payroll_append_only ON %I', t);
        EXECUTE format('CREATE TRIGGER payroll_append_only BEFORE UPDATE OR DELETE ON %I '
            'FOR EACH ROW EXECUTE FUNCTION payroll_append_only()', t);
    END LOOP;
END
$$;
