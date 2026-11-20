-- Inventory and order turnaround, slice S1 (M1): four new account roles.
--
-- `INVENTORY`, `COGS`, `STOCK_ADJUSTMENT` and `GRNI` join the sixteen roles
-- the named `account_role_mappings_role_check` already allows (the ten
-- original roles, the four FX roles from 000134 and the two intercompany
-- roles from 000139). The constraint is found by its definition, dropped and
-- re-added under the same name with the full vocabulary, so a tenant that
-- already holds FX and intercompany mappings keeps every row: the change is
-- additive and every existing value satisfies the wider check.
--
-- Idempotent: the block drops whatever check mentions `AR_CONTROL` and adds
-- the named constraint again, so a second run ends in the same state.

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
        ALTER TABLE account_role_mappings
            ADD CONSTRAINT account_role_mappings_role_check
            CHECK (account_role IN (
                'AR_CONTROL', 'AP_CONTROL', 'CUSTOMER_ADVANCE',
                'VENDOR_ADVANCE', 'REVENUE_DEFAULT', 'EXPENSE_DEFAULT',
                'TAX_PAYABLE', 'TAX_RECEIVABLE', 'BANK_FEES', 'SUSPENSE',
                'FX_GAIN_REALIZED', 'FX_LOSS_REALIZED',
                'FX_UNREALIZED_GAIN', 'FX_UNREALIZED_LOSS',
                'INTERCOMPANY_DUE_FROM', 'INTERCOMPANY_DUE_TO',
                'INVENTORY', 'COGS', 'STOCK_ADJUSTMENT', 'GRNI'));
    END IF;
END $$;
