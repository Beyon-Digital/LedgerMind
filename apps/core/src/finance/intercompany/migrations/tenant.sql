-- E05 — Intercompany saga and counterpart reconciliation (tenant schema).
--
--   * `ic_operations` — the per-side saga row. The SAME table shape lives
--     on both entities' data planes: the origin's copy records side A
--     (`recorded_side='A'`), the counterpart's copy side B (`'B'`). Both
--     hash the shared `intent_digest`, link by the stable
--     `correlation_id`, and carry this side's own book/treatment — ADR-07:
--     durable correlation + idempotent steps, never a distributed
--     transaction. Explicit states:
--       A: PREPARED → SIDE_A_COMMITTED → SIDE_B_COMMITTED → RECONCILED
--          (+ FAILED, COMPENSATION_REQUIRED → COMPENSATED)
--       B: PENDING_ACCEPTANCE → SIDE_B_COMMITTED → RECONCILED
--          (+ REJECTED, FAILED, COMPENSATED)
--     Compensation is an authorized NEW accounting effect — the committed
--     journal is never deleted or mutated; the mirror journal reverses it.
--
-- Idempotent: CREATE TABLE IF NOT EXISTS / CREATE INDEX IF NOT EXISTS /
-- DROP TRIGGER IF EXISTS + CREATE TRIGGER / CREATE OR REPLACE FUNCTION.
-- VARCHAR + CHECK vocabularies (no enum types). No CREATE INDEX
-- CONCURRENTLY (template application wraps in an outer transaction).

-- ---------------------------------------------------------------------------
-- Widen `account_role_mappings` — add the two intercompany roles so the
-- due-to/due-from spine resolves through the same (book, role, currency)
-- table every sibling lane uses (C06/E01 precedent: lanes widen sibling
-- CHECKs via migration, never by editing files).
-- ---------------------------------------------------------------------------

DO $$
DECLARE
    c record;
BEGIN
    IF EXISTS (SELECT 1 FROM pg_class WHERE relname = 'account_role_mappings'
               AND relnamespace = current_schema()::regnamespace) THEN
        FOR c IN
            SELECT con.conname AS name
            FROM pg_constraint con
            JOIN pg_class rel ON rel.oid = con.conrelid
            JOIN pg_namespace nsp ON nsp.oid = rel.relnamespace
            WHERE rel.relname = 'account_role_mappings'
              AND nsp.nspname = current_schema()
              AND con.contype = 'c'
              AND pg_get_constraintdef(con.oid) ILIKE '%AR_CONTROL%'
        LOOP
            EXECUTE format('ALTER TABLE account_role_mappings DROP CONSTRAINT %I', c.name);
        END LOOP;
        IF NOT EXISTS (
            SELECT 1 FROM pg_constraint con
            JOIN pg_class rel ON rel.oid = con.conrelid
            JOIN pg_namespace nsp ON nsp.oid = rel.relnamespace
            WHERE rel.relname = 'account_role_mappings'
              AND nsp.nspname = current_schema()
              AND con.conname = 'account_role_mappings_role_check'
        ) THEN
            ALTER TABLE account_role_mappings
                ADD CONSTRAINT account_role_mappings_role_check
                CHECK (account_role IN (
                    'AR_CONTROL', 'AP_CONTROL', 'CUSTOMER_ADVANCE',
                    'VENDOR_ADVANCE', 'REVENUE_DEFAULT', 'EXPENSE_DEFAULT',
                    'TAX_PAYABLE', 'TAX_RECEIVABLE', 'BANK_FEES', 'SUSPENSE',
                    'FX_GAIN_REALIZED', 'FX_LOSS_REALIZED',
                    'FX_UNREALIZED_GAIN', 'FX_UNREALIZED_LOSS',
                    'INTERCOMPANY_DUE_FROM', 'INTERCOMPANY_DUE_TO'));
        END IF;
    END IF;
END $$;

-- ---------------------------------------------------------------------------
-- The saga rows.
-- ---------------------------------------------------------------------------

CREATE TABLE IF NOT EXISTS ic_operations (
    operation_id UUID PRIMARY KEY,
    entity_id UUID NOT NULL REFERENCES legal_entity_profile (entity_id),
    correlation_id VARCHAR(64) NOT NULL,
    recorded_side VARCHAR(1) NOT NULL,
    counterpart_entity_id UUID NOT NULL,
    counterpart_tenant_id UUID NOT NULL,
    operation_kind VARCHAR(8) NOT NULL,
    transaction_currency VARCHAR(3) NOT NULL,
    transaction_amount NUMERIC(28,4) NOT NULL,
    accounting_date DATE NOT NULL,
    book_id UUID NOT NULL,
    debit_role VARCHAR(31) NOT NULL,
    credit_role VARCHAR(31) NOT NULL,
    rate_version_id UUID,
    state VARCHAR(24) NOT NULL,
    intent_digest VARCHAR(64) NOT NULL,
    prepared_by UUID NOT NULL,
    prepared_command_id UUID NOT NULL,
    approval_id UUID,
    committed_journal_id UUID,
    committed_command_id UUID,
    committed_at TIMESTAMPTZ,
    compensation_journal_id UUID,
    compensation_command_id UUID,
    failure_code VARCHAR(40),
    failure_reason VARCHAR(255),
    row_version BIGINT NOT NULL DEFAULT 1,
    detail JSONB NOT NULL DEFAULT '{}'::jsonb,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (entity_id, correlation_id),
    CHECK (recorded_side IN ('A', 'B')),
    CHECK (operation_kind IN ('TRANSFER')),
    CHECK (state IN (
        'PREPARED', 'PENDING_ACCEPTANCE',
        'SIDE_A_COMMITTED', 'SIDE_B_COMMITTED', 'RECONCILED',
        'COMPENSATION_REQUIRED', 'COMPENSATED',
        'REJECTED', 'FAILED')),
    CHECK (transaction_amount > 0),
    CHECK (row_version > 0),
    -- Every role pair carries the lane's due-to/due-from spine on the
    -- correct leg of this side's treatment.
    CHECK ((recorded_side = 'A' AND debit_role = 'INTERCOMPANY_DUE_FROM')
        OR (recorded_side = 'B' AND credit_role = 'INTERCOMPANY_DUE_TO')),
    CHECK (debit_role <> credit_role)
);
CREATE INDEX IF NOT EXISTS idx_ic_operations_entity
    ON ic_operations (entity_id, state, correlation_id);
CREATE INDEX IF NOT EXISTS idx_ic_operations_correlation
    ON ic_operations (correlation_id);

-- ---------------------------------------------------------------------------
-- Guards — row_version CAS, frozen identity fields, per-side edge
-- whitelists, terminal-state walls, write-once commit/compensation stamps.
-- DELETE is denied outright: the saga is an audit trail.
-- ---------------------------------------------------------------------------

CREATE OR REPLACE FUNCTION ic_append_only() RETURNS trigger AS $$
BEGIN
    RAISE EXCEPTION 'append_only:%', TG_TABLE_NAME USING ERRCODE = 'P0001';
END;
$$ LANGUAGE plpgsql;

CREATE OR REPLACE FUNCTION ic_state_guard() RETURNS trigger AS $$
BEGIN
    IF TG_OP = 'DELETE' THEN
        RAISE EXCEPTION 'append_only:%', TG_TABLE_NAME USING ERRCODE = 'P0001';
    END IF;
    IF NEW.row_version <> OLD.row_version + 1 THEN
        RAISE EXCEPTION 'row_version_cas:%', TG_TABLE_NAME USING ERRCODE = 'P0001';
    END IF;
    IF NEW.operation_id IS DISTINCT FROM OLD.operation_id
        OR NEW.entity_id IS DISTINCT FROM OLD.entity_id
        OR NEW.correlation_id IS DISTINCT FROM OLD.correlation_id
        OR NEW.recorded_side IS DISTINCT FROM OLD.recorded_side
        OR NEW.counterpart_entity_id IS DISTINCT FROM OLD.counterpart_entity_id
        OR NEW.counterpart_tenant_id IS DISTINCT FROM OLD.counterpart_tenant_id
        OR NEW.operation_kind IS DISTINCT FROM OLD.operation_kind
        OR NEW.transaction_currency IS DISTINCT FROM OLD.transaction_currency
        OR NEW.transaction_amount IS DISTINCT FROM OLD.transaction_amount
        OR NEW.accounting_date IS DISTINCT FROM OLD.accounting_date
        OR NEW.book_id IS DISTINCT FROM OLD.book_id
        OR NEW.debit_role IS DISTINCT FROM OLD.debit_role
        OR NEW.credit_role IS DISTINCT FROM OLD.credit_role
        OR NEW.rate_version_id IS DISTINCT FROM OLD.rate_version_id
        OR NEW.intent_digest IS DISTINCT FROM OLD.intent_digest
        OR NEW.prepared_by IS DISTINCT FROM OLD.prepared_by
        OR NEW.prepared_command_id IS DISTINCT FROM OLD.prepared_command_id
        OR NEW.created_at IS DISTINCT FROM OLD.created_at THEN
        RAISE EXCEPTION 'frozen_field:%', TG_TABLE_NAME USING ERRCODE = 'P0001';
    END IF;
    -- Write-once stamps.
    IF OLD.committed_journal_id IS NOT NULL
        AND NEW.committed_journal_id IS DISTINCT FROM OLD.committed_journal_id THEN
        RAISE EXCEPTION 'committed_journal_frozen:%', TG_TABLE_NAME USING ERRCODE = 'P0001';
    END IF;
    IF OLD.compensation_journal_id IS NOT NULL
        AND NEW.compensation_journal_id IS DISTINCT FROM OLD.compensation_journal_id THEN
        RAISE EXCEPTION 'compensation_journal_frozen:%', TG_TABLE_NAME USING ERRCODE = 'P0001';
    END IF;
    IF NEW.state IS DISTINCT FROM OLD.state THEN
        IF OLD.state IN ('RECONCILED','COMPENSATED','REJECTED','FAILED') THEN
            RAISE EXCEPTION 'lifecycle_terminal:%', TG_TABLE_NAME USING ERRCODE = 'P0001';
        END IF;
        IF NOT (
            (OLD.recorded_side = 'A' AND (
                (OLD.state = 'PREPARED' AND NEW.state IN ('SIDE_A_COMMITTED','FAILED'))
             OR (OLD.state = 'SIDE_A_COMMITTED' AND NEW.state IN ('SIDE_B_COMMITTED','COMPENSATION_REQUIRED','FAILED'))
             OR (OLD.state = 'SIDE_B_COMMITTED' AND NEW.state IN ('RECONCILED','FAILED'))
             OR (OLD.state = 'COMPENSATION_REQUIRED' AND NEW.state IN ('COMPENSATED','FAILED'))))
         OR (OLD.recorded_side = 'B' AND (
                (OLD.state = 'PENDING_ACCEPTANCE' AND NEW.state IN ('SIDE_B_COMMITTED','REJECTED','FAILED','COMPENSATED'))
             OR (OLD.state = 'SIDE_B_COMMITTED' AND NEW.state IN ('RECONCILED','FAILED'))))
        ) THEN
            RAISE EXCEPTION 'lifecycle_edge:% -> %', OLD.state, NEW.state
                USING ERRCODE = 'P0001';
        END IF;
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS ic_operations_delete_guard ON ic_operations;
CREATE TRIGGER ic_operations_delete_guard BEFORE DELETE
    ON ic_operations FOR EACH ROW EXECUTE FUNCTION ic_append_only();
DROP TRIGGER IF EXISTS ic_operations_state_guard ON ic_operations;
CREATE TRIGGER ic_operations_state_guard BEFORE UPDATE
    ON ic_operations FOR EACH ROW EXECUTE FUNCTION ic_state_guard();
