-- Payment runs that pay salaries (spec payroll-india, requirement 13): the same
-- runs, files and life cycle, with an employee where a run of bills has an
-- approved payment. `purpose` keeps them out of every read of ordinary runs.

ALTER TABLE payment_runs ADD COLUMN IF NOT EXISTS purpose VARCHAR(8) NOT NULL DEFAULT 'BILLS'
    CHECK (purpose IN ('BILLS','SALARY'));

ALTER TABLE payment_run_lines ALTER COLUMN intent_id DROP NOT NULL;
ALTER TABLE payment_run_lines
    ADD COLUMN IF NOT EXISTS employee_id UUID REFERENCES payroll_employees (employee_id);
ALTER TABLE payment_run_lines
    ADD COLUMN IF NOT EXISTS beneficiary_id UUID REFERENCES beneficiary_details (beneficiary_id);
-- The bank details the run was made with.
ALTER TABLE payment_run_lines ADD COLUMN IF NOT EXISTS beneficiary_revision BIGINT;
ALTER TABLE payment_run_lines ADD COLUMN IF NOT EXISTS salary_payment_id UUID
    REFERENCES payroll_salary_payments (payment_id);

-- PAID was `payment_id` and `bank_line_id`; a salary is recorded for the whole run.
ALTER TABLE payment_run_lines DROP CONSTRAINT IF EXISTS payment_run_lines_check2;
ALTER TABLE payment_run_lines DROP CONSTRAINT IF EXISTS payment_run_lines_check3;
ALTER TABLE payment_run_lines DROP CONSTRAINT IF EXISTS payment_run_lines_paid_check;
ALTER TABLE payment_run_lines ADD CONSTRAINT payment_run_lines_paid_check CHECK (
    CASE WHEN employee_id IS NULL
         THEN (state = 'PAID') = (payment_id IS NOT NULL)
              AND (state = 'PAID') = (bank_line_id IS NOT NULL)
              AND salary_payment_id IS NULL
         ELSE (state = 'PAID') = (salary_payment_id IS NOT NULL)
              AND payment_id IS NULL AND bank_line_id IS NULL END);
ALTER TABLE payment_run_lines DROP CONSTRAINT IF EXISTS payment_run_lines_pays_check;
ALTER TABLE payment_run_lines ADD CONSTRAINT payment_run_lines_pays_check CHECK (
    num_nonnulls(intent_id, employee_id) = 1
    AND num_nulls(employee_id, beneficiary_id, beneficiary_revision) IN (0, 3));
CREATE UNIQUE INDEX IF NOT EXISTS uq_payment_run_lines_employee
    ON payment_run_lines (run_id, employee_id) WHERE employee_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_payment_run_lines_salaries
    ON payment_run_lines (employee_id) WHERE state IN ('INCLUDED','IN_FILE');

-- The guards of 000410, with the new columns frozen too.
CREATE OR REPLACE FUNCTION payment_run_purpose_guard() RETURNS trigger AS $$
BEGIN
    IF NEW.purpose <> OLD.purpose THEN
        RAISE EXCEPTION 'frozen_column_violation:payment_runs';
    END IF;
    RETURN NEW;
END
$$ LANGUAGE plpgsql;
DROP TRIGGER IF EXISTS payment_run_purpose_guard ON payment_runs;
CREATE TRIGGER payment_run_purpose_guard BEFORE UPDATE ON payment_runs
    FOR EACH ROW EXECUTE FUNCTION payment_run_purpose_guard();

CREATE OR REPLACE FUNCTION payment_run_line_employee_guard() RETURNS trigger AS $$
BEGIN
    IF (NEW.employee_id, NEW.beneficiary_id, NEW.beneficiary_revision)
       IS DISTINCT FROM (OLD.employee_id, OLD.beneficiary_id, OLD.beneficiary_revision) THEN
        RAISE EXCEPTION 'frozen_column_violation:payment_run_lines';
    END IF;
    RETURN NEW;
END
$$ LANGUAGE plpgsql;
DROP TRIGGER IF EXISTS payment_run_line_employee_guard ON payment_run_lines;
CREATE TRIGGER payment_run_line_employee_guard BEFORE UPDATE ON payment_run_lines
    FOR EACH ROW EXECUTE FUNCTION payment_run_line_employee_guard();
